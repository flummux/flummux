//! The maps of keys, one per key table, and the builder that fills them from
//! binding specs.

use std::collections::HashMap;

use flummux_config::{BindingSpec, Origin, Table};

use super::{Binding, Bound, parse};
use crate::command::CommandError;
use crate::format::{Environment, Reading};
use crate::keys::Key;
use crate::settings::SettingsError;

/// Which of a [`KeyTable`](super::KeyTable)'s key tables a key is looked up
/// in. The default is the prefix table, where a key typed after the prefix
/// goes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TableId(usize);

impl TableId {
    /// The table of keys typed after the prefix.
    pub(crate) const PREFIX: TableId = TableId(0);
    /// The table of keys typed without the prefix.
    pub(crate) const ROOT: TableId = TableId(1);
    /// Copy mode's table under `mode-keys = "emacs"`.
    pub(crate) const COPY_MODE: TableId = TableId(2);
    /// Copy mode's table under `mode-keys = "vi"`.
    pub(crate) const COPY_MODE_VI: TableId = TableId(3);
    /// The first id of a table declared under `[key-tables]`.
    const FIRST_NAMED: usize = 4;

    /// The position of this table's map in a [`KeyTable`](super::KeyTable).
    pub(super) fn index(self) -> usize {
        self.0
    }
}

/// The ids of the tables declared under `[key-tables]`, which follow the
/// built-in tables in the order of `names`.
pub(super) fn named_ids(names: &[String]) -> HashMap<String, TableId> {
    names
        .iter()
        .enumerate()
        .map(|(position, name)| (name.clone(), TableId(position + TableId::FIRST_NAMED)))
        .collect()
}

/// The table named `name`: `prefix`, `root`, `copy-mode`, `copy-mode-vi`
/// or one of `names`.
pub(super) fn find(names: &HashMap<String, TableId>, name: &str) -> Option<TableId> {
    match name {
        "prefix" => Some(TableId::PREFIX),
        "root" => Some(TableId::ROOT),
        "copy-mode" => Some(TableId::COPY_MODE),
        "copy-mode-vi" => Some(TableId::COPY_MODE_VI),
        _ => names.get(name).copied(),
    }
}

/// Calls `visit` on every binding `binding` can run: each of its
/// [`leaves`](Binding::leaves), and for a leaf that opens `choose-tree` with
/// a template, every binding of that template's command, however deeply
/// nested.
fn each_runnable(
    binding: &Binding,
    visit: &mut dyn FnMut(&Binding) -> Result<(), String>,
) -> Result<(), String> {
    for leaf in binding.leaves() {
        visit(leaf)?;
        if let Binding::ChooseTree(options) = leaf
            && let Some(template) = options.template()
        {
            for sample in template.sample_bindings() {
                each_runnable(&sample.map_err(|error| error.to_string())?, visit)?;
            }
        }
    }
    Ok(())
}

/// Why `leaf` cannot be bound to a key, if it cannot: it prints, sources a
/// relative path or switches to a key table that is not one of `names`.
fn leaf_check(leaf: &Binding, names: &HashMap<String, TableId>) -> Result<(), String> {
    if let Some(name) = leaf.prints() {
        return Err(format!(
            "{name} prints to the command line, so it cannot be bound to a key"
        ));
    }
    if let Binding::SourceFile(Some(path)) = leaf
        && !path.is_absolute()
        && !path.starts_with("~")
    {
        return Err(CommandError::RelativeConfigPath(path.clone()).to_string());
    }
    if let Binding::SwitchClient(table) = leaf
        && find(names, table).is_none()
    {
        return Err(CommandError::KeyTableNotFound(table.clone()).to_string());
    }
    Ok(())
}

/// The key and binding `spec` stands for, or `None` for an unbind. A switch
/// to a key table must name one of `names`, `prefix` or `root`. The command
/// of a `choose-tree` template is checked as the binding's own is. The
/// formats of both read `environment`.
fn resolve(
    spec: &BindingSpec,
    names: &HashMap<String, TableId>,
    environment: &Environment,
) -> Result<(Key, Option<Binding>), SettingsError> {
    let at = || spec.origin.to_string();
    let key = spec.key.parse::<Key>().map_err(|e| SettingsError {
        at: at(),
        message: e.to_string(),
    })?;
    let binding = spec
        .command
        .as_deref()
        .map(|line| parse::parse_line(line, Some(environment)))
        .transpose()
        .map_err(|e| SettingsError {
            at: at(),
            message: e.to_string(),
        })?;
    if let Some(binding) = &binding {
        each_runnable(binding, &mut |leaf| leaf_check(leaf, names))
            .map_err(|message| SettingsError { at: at(), message })?;
    }
    Ok((key, binding))
}

/// The warning for a default `send-prefix` on `key` that took that key from
/// the default binding `taken`, or `None` when `taken` is not a default.
fn clash_warning(key: &str, taken: &Origin) -> Option<String> {
    let Origin::Default { action, variant } = taken else {
        return None;
    };
    let lost = Origin::Action {
        action: action.clone(),
        variant: variant.clone(),
    };
    Some(format!(
        "prefix {key:?} is also the default key of {lost}, so pressing it twice sends the prefix; set {lost} to keep it"
    ))
}

/// Applies binding specs, in order, to one map of keys per key table: a later
/// spec replaces an earlier one on the same key, except that two user specs on
/// one key are an error.
pub(super) struct Builder<'a> {
    /// The tables declared under `[key-tables]`.
    names: &'a HashMap<String, TableId>,
    /// What each key is bound to, by [`TableId::index`].
    tables: Vec<HashMap<Key, Bound>>,
    /// Where each key of the prefix table was last set.
    set_by: HashMap<Key, &'a Origin>,
    /// Where the user bound each key of each table.
    written_by: HashMap<(TableId, Key), &'a Origin>,
    /// Default keys that a default `send-prefix` took, with the warning.
    clashes: Vec<(Key, String)>,
    /// The environment the formats read, and what they warn about.
    reading: &'a mut Reading,
}

impl<'a> Builder<'a> {
    /// A builder of the built-in tables and the `names` declared under
    /// `[key-tables]` (see [`named_ids`]), all empty. The formats of the
    /// bindings read the environment of `reading`, which gathers a warning
    /// for each variable that is not set.
    pub(super) fn new(names: &'a HashMap<String, TableId>, reading: &'a mut Reading) -> Self {
        let count = names.len() + TableId::FIRST_NAMED;
        Builder {
            names,
            tables: vec![HashMap::new(); count],
            set_by: HashMap::new(),
            written_by: HashMap::new(),
            clashes: Vec::new(),
            reading,
        }
    }

    /// Applies `spec`; `prefix2` is the second prefix key, if one is set.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] naming `spec` when its table is not declared, its key
    /// or command is invalid, it binds a key the user bound already in the
    /// same table, or it sends `prefix2` when there is none.
    pub(super) fn add(
        &mut self,
        spec: &'a BindingSpec,
        prefix2: Option<u8>,
    ) -> Result<(), SettingsError> {
        let table = self.table_of(spec)?;
        let (key, binding) = resolve(spec, self.names, self.reading.environment())?;
        if spec.origin.is_user()
            && let Some(first) = self.written_by.insert((table, key), &spec.origin)
        {
            return Err(SettingsError {
                at: spec.origin.to_string(),
                message: format!("key {:?} is already bound by {first}", spec.key),
            });
        }
        let mut sends_prefix2 = false;
        if let Some(binding) = &binding {
            each_runnable(binding, &mut |leaf| {
                sends_prefix2 |= *leaf == Binding::SendPrefix { second: true };
                if let Some(format) = leaf.own_format() {
                    self.reading
                        .note_unset(&spec.origin.to_string(), format.source());
                }
                Ok(())
            })
            .map_err(|message| SettingsError {
                at: spec.origin.to_string(),
                message,
            })?;
        }
        if sends_prefix2 && prefix2.is_none() {
            return Err(SettingsError {
                at: spec.origin.to_string(),
                message: "send-prefix -2 needs prefix2".into(),
            });
        }
        if table == TableId::PREFIX {
            self.track_prefix_clash(key, spec, binding.as_ref());
        }
        self.bind(table, key, binding, spec.repeat);
        Ok(())
    }

    /// The table `spec` binds a key in.
    fn table_of(&self, spec: &BindingSpec) -> Result<TableId, SettingsError> {
        match &spec.table {
            Table::Prefix => Ok(TableId::PREFIX),
            Table::Root => Ok(TableId::ROOT),
            Table::CopyMode => Ok(TableId::COPY_MODE),
            Table::CopyModeVi => Ok(TableId::COPY_MODE_VI),
            Table::Named(name) => self.names.get(name).copied().ok_or_else(|| SettingsError {
                at: spec.origin.to_string(),
                message: CommandError::KeyTableNotFound(name.clone()).to_string(),
            }),
        }
    }

    /// Notes where `key` of the prefix table was set, and whether a default
    /// `send-prefix` took it from a default binding.
    fn track_prefix_clash(&mut self, key: Key, spec: &'a BindingSpec, binding: Option<&Binding>) {
        self.clashes.retain(|(clashed, ..)| *clashed != key);
        if let Some(Binding::SendPrefix { .. }) = binding
            && !spec.origin.is_user()
            && let Some(warning) = self
                .set_by
                .get(&key)
                .and_then(|taken| clash_warning(&spec.key, taken))
        {
            self.clashes.push((key, warning));
        }
        if binding.is_some() {
            self.set_by.insert(key, &spec.origin);
        } else {
            self.set_by.remove(&key);
        }
    }

    /// Binds `key` in `table`, or unbinds it when `binding` is `None`.
    fn bind(&mut self, table: TableId, key: Key, binding: Option<Binding>, repeat: bool) {
        let Some(keys) = self.tables.get_mut(table.index()) else {
            return;
        };
        match binding {
            Some(binding) => keys.insert(key, Bound { binding, repeat }),
            None => keys.remove(&key),
        };
    }

    /// The finished tables, by [`TableId::index`], and what the user should be
    /// told about them.
    pub(super) fn finish(self) -> (Vec<HashMap<Key, Bound>>, Vec<String>) {
        let warnings = self
            .clashes
            .into_iter()
            .map(|(_, warning)| warning)
            .collect();
        (self.tables, warnings)
    }
}
