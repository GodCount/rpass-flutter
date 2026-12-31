use std::char;
use std::collections::HashMap;
use std::io::Read;
use std::sync::RwLock;
use std::{collections::HashSet, fs::File};

use flutter_rust_bridge::{BaseAsyncRuntime, DartFnFuture, frb};
use keepass::config::{DatabaseVersion, KDBX4_CURRENT_MINOR_VERSION};
use keepass::db::merge::MergeError;
use keepass::db::{
    AttachmentId, CUSTOM_COLOR_CHANGED, CUSTOM_DATABASE_CONFIG_CHANGED,
    CUSTOM_HISTORY_MAX_ITEMS_CHANGED, CUSTOM_HISTORY_MAX_SIZE_CHANGED,
    CUSTOM_MAINTENANCE_HISTORY_DAYS_CHANGED, CUSTOM_MASTER_KEY_CHANGE_FORCE_CHANGED,
    CUSTOM_MASTER_KEY_CHANGE_REC_CHANGED, CUSTOM_MEMORY_PROTECTION_CHANGED, CannotDeleteRootError,
    CustomIconId, CustomIconNotFoundError, DatabaseFormatError, DatabaseOpenError,
    DatabaseSaveError, DestinationGroupNotFoundError, DuplicateEntryIdError, DuplicateGroupIdError,
    EntryId, GroupId, GroupRef, MoveGroupError, Value,
};

use keepass::error::{DatabaseKeyError, DatabaseVersionParseError, RandomError};
use keepass::{
    Database, DatabaseKey, KeyFile,
    config::{DatabaseConfig, KdfConfig as KdfConfig2},
    db::{EntryRef, Error as UuidError, Uuid, uuid_by_str},
};

use chrono::{Duration, NaiveDateTime};
pub use keepass::{
    config::{
        CompressionConfig, InnerCipherConfig, OuterCipherConfig, VariantDictionaryValue,
        Version as Argon2Version,
    },
    db::{
        AutoType, AutoTypeAssociation, Color, CustomDataItem, CustomDataValue,
        DataTransferObfuscation, MemoryProtection, Times,
        merge::{
            MergeEventTarget as MergeEventTarget2, MergeEventType, MergeLog as MergeLog2, MetaField,
        },
    },
};

pub use infer::MatcherType;

use log::{info, warn};
use utils_proc_macro::frb_string_constant;
use zeroize::Zeroize;

use crate::api::kdbx::KdbxAction::UpdateSyncEntry;
use crate::api::utils::{
    atomic_write, contains_domain, random_bytes, simple_to_domain, transform_xor,
};
use crate::frb_generated::{FLUTTER_RUST_BRIDGE_HANDLER, StreamSink};

frb_string_constant! {
    KdbxKey {
        KEY_TITLE = "Title",
        KEY_URL = "URL",
        KEY_URL1 = "URL1",
        KEY_URL2 = "URL2",
        KEY_URL3 = "URL3",
        KEY_URL4 = "URL4",
        KEY_URL5 = "URL5",
        KEY_USER_NAME = "UserName",
        KEY_EMAIL = "Email",
        KEY_PASSWORD = "Password",
        KEY_NOTES = "Notes",
        KEY_OTP = "OTPAuth",

        SPECIAL_KEY_TAGS = "Tags",
        SPECIAL_KEY_ATTACH = "Attach",
        SPECIAL_KEY_EXPIRES = "Expires",
        SPECIAL_KEY_AUTO_TYPE = "AutoType",
        SPECIAL_KEY_AUTO_FILL_PACKAGE_NAME = "AutoFillPackageName",
    }
}

frb_string_constant! {
    PasswordCharacterSet {
        PASS_LOWER_CASE_LETTERS = "qwertyuiopasdfghjklzxcvbnm",
        PASS_UPPER_CASE_LETTERS = "QWERTYUIOPASDFGHJKLZXCVBNM",
        PASS_NUMBERS = "0123456789",
        PASS_SYMBOLS = r#"!@#$%^&*_-=+"',./\:;?`|~"#,
        PASS_BRACKETS = "()[]{}<>",
    }
}

const KDBX_KEY_ALL: [&str; 17] = [
    KEY_TITLE,
    KEY_URL,
    KEY_URL1,
    KEY_URL2,
    KEY_URL3,
    KEY_URL4,
    KEY_URL5,
    KEY_USER_NAME,
    KEY_EMAIL,
    KEY_PASSWORD,
    KEY_NOTES,
    KEY_OTP,
    SPECIAL_KEY_TAGS,
    SPECIAL_KEY_ATTACH,
    SPECIAL_KEY_EXPIRES,
    SPECIAL_KEY_AUTO_TYPE,
    SPECIAL_KEY_AUTO_FILL_PACKAGE_NAME,
];

static MAP_FIELD_TABLE: phf::Map<&'static str, &'static str> = phf::phf_map! {
    "t" => KEY_TITLE,
    "title"=> KEY_TITLE,
    "url"=> KEY_URL,
    "u"=> KEY_USER_NAME,
    "user"=> KEY_USER_NAME,
    "e"=> KEY_EMAIL,
    "email"=> KEY_EMAIL,
    "n"=> KEY_NOTES,
    "note"=> KEY_NOTES,
    "p"=> KEY_PASSWORD,
    "password"=> KEY_PASSWORD,
    "otp"=> KEY_OTP,
    "OTPAuth"=> KEY_OTP,
    "url1"=> KEY_URL1,
    "url2"=> KEY_URL2,
    "url3"=> KEY_URL3,
    "url4"=> KEY_URL4,
    "url5"=> KEY_URL5,

    // 特殊字段
    "tag"=> SPECIAL_KEY_TAGS,
    "g"=> "Group",
    "group"=> "Group",
};

const DEFAULT_AUTO_TYPE_SEQUENCE: &str = "{UserName}{TAB}{Password}{ENTER}";

const AUTOFILL_FIELD_ID: &str = "id";
const AUTOFILL_FIELD_LABEL: &str = "label";
const AUTOFILL_FIELD_USERNAME: &str = "username";
const AUTOFILL_FIELD_EMAIL: &str = "email";
const AUTOFILL_FIELD_PASSWORD: &str = "password";
const AUTOFILL_FIELD_OTP: &str = "otp";

const CUSTOM_DATA_SYNC_UUID: &str = "sync_account_uuid"; // 向后兼容，保持小写

#[derive(Debug, Clone)]
pub enum KdbxEvent {
    Progress(KdbxProgress),
}

#[derive(Debug, Clone)]
pub enum KdbxProgress {
    ReadFile,
    Decrypt,
    Decompress,
    Deserialize,

    ComputeKey,

    Serialize,
    Compress,
    Encrypt,
    WriteFile,
}

impl From<&str> for KdbxProgress {
    fn from(value: &str) -> Self {
        match value {
            "read_file" => KdbxProgress::ReadFile,
            "decrypt" => KdbxProgress::Decrypt,
            "decompress" => KdbxProgress::Decompress,
            "deserialize" => KdbxProgress::Deserialize,

            "compute_key" => KdbxProgress::ComputeKey,

            "serialize" => KdbxProgress::Serialize,
            "compress" => KdbxProgress::Compress,
            "encrypt" => KdbxProgress::Encrypt,
            "write_file" => KdbxProgress::WriteFile,

            _ => KdbxProgress::ComputeKey,
        }
    }
}

#[frb(
    opaque,
    dart_code = r#"
  static final streams = Expando<Stream<KdbxEvent>>();

  static Kdbx createAndSink({
    required Credentials credentials,
    KdbxConfig? config,
    String? filepath,
  }) {
    final sink = RustStreamSink<KdbxEvent>();
    final kdbx = Kdbx.create(
      credentials: credentials,
      config: config,
      filepath: filepath,
      sink: sink,
    );
    streams[kdbx] = sink.stream;
    return kdbx;
  }

  static Future<Kdbx> openAndSink({
    required Credentials credentials,
    required String filepath,
    ValueChanged<Stream<KdbxEvent>>? onStream,
  }) async {
    final sink = RustStreamSink<KdbxEvent>();
    Stream<KdbxEvent>? stream;
    final kdbx = await Kdbx.open(
      credentials: credentials,
      filepath: filepath,
      sink: sink,
      callback: () {
        stream = sink.stream.asBroadcastStream();
        onStream?.call(stream!);
      },
    );
    streams[kdbx] = stream ?? sink.stream.asBroadcastStream();
    return kdbx;
  }

  static Future<Kdbx> openBytesAndSink({
    required Credentials credentials,
    required List<int> bytes,
    String? filepath,
    ValueChanged<Stream<KdbxEvent>>? onStream,
  }) async {
    final sink = RustStreamSink<KdbxEvent>();
    Stream<KdbxEvent>? stream;
    final kdbx = await Kdbx.openBytes(
      credentials: credentials,
      bytes: bytes,
      filepath: filepath,
      sink: sink,
      callback: () {
        stream = sink.stream.asBroadcastStream();
        onStream?.call(stream!);
      },
    );
    streams[kdbx] = stream ?? sink.stream.asBroadcastStream();
    return kdbx;
  }
"#
)]
pub struct Kdbx {
    sink: Option<StreamSink<KdbxEvent>>,
    database: RwLock<Database>,
    credentials: Credentials,
    filepath: Option<String>,
}

impl Kdbx {
    #[frb(sync)]
    pub fn create(
        credentials: Credentials,
        config: Option<KdbxConfig>,
        filepath: Option<String>,
        sink: Option<StreamSink<KdbxEvent>>,
    ) -> Self {
        let mut database = if let Some(config) = config {
            Database::with_config(config.into())
        } else {
            Database::new()
        };

        database.meta.generator = Some("frb_keepass".into());

        let mut root = database.root_mut();
        root.name = "Default".into();
        root.times.last_modification = Some(Times::now());

        database.meta.master_key_change_rec = Some(15);
        database.meta.master_key_change_force = Some(30);

        Self::enable_recyclebin(&mut database);

        database.meta.master_key_changed = Some(Times::now());

        Self {
            sink,
            database: RwLock::new(database),
            credentials,
            filepath,
        }
    }

    fn enable_recyclebin(db: &mut Database) {
        if let Some(uuid) = db.meta.recyclebin_uuid
            && db.group(GroupId::from_uuid(uuid)).is_some()
        {
            if db.meta.recyclebin_enabled != Some(true) {
                db.meta.recyclebin_enabled = Some(true);
                db.meta.recyclebin_changed = Some(Times::now());
            }
            return;
        }

        let uuid = {
            let mut root = db.root_mut();
            let mut recycle = root.add_group();

            recycle.set_icon_builtin(43);
            recycle.name = "Recycle Bin".into();
            recycle.enable_autotype = Some(false);
            recycle.enable_searching = Some(false);
            recycle.enable_display = Some(false);
            recycle.id().uuid()
        };

        db.meta.recyclebin_enabled = Some(true);
        db.meta.recyclebin_uuid = Some(uuid);
        db.meta.recyclebin_changed = Some(Times::now());
    }

    pub fn open(
        credentials: Credentials,
        filepath: String,
        callback: impl Fn() -> DartFnFuture<()> + Send + 'static,
        sink: Option<StreamSink<KdbxEvent>>,
    ) -> Result<Self, KdbxError> {
        let _ = sink
            .as_ref()
            .map(|sink| sink.add(KdbxEvent::Progress(KdbxProgress::ReadFile)));

        let mut file = File::open(&filepath)?;

        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;

        Self::open_bytes(credentials, bytes, Some(filepath), callback, sink)
    }

    pub fn open_bytes(
        credentials: Credentials,
        bytes: Vec<u8>,
        filepath: Option<String>,
        callback: impl Fn() -> DartFnFuture<()> + Send + 'static,
        sink: Option<StreamSink<KdbxEvent>>,
    ) -> Result<Self, KdbxError> {
        FLUTTER_RUST_BRIDGE_HANDLER
            .async_runtime()
            .spawn(async move { callback().await });

        let sink2 = sink.clone();
        let mut database = Database::parse(
            &bytes,
            credentials.try_legacy_key(),
            Some(&move |step| {
                if let Some(sink) = &sink2 {
                    let _ = sink.add(KdbxEvent::Progress(KdbxProgress::from(step)));
                }
            }),
        )?;

        database.config.version = DatabaseVersion::KDB4(KDBX4_CURRENT_MINOR_VERSION);

        Ok(Self {
            sink,
            database: RwLock::new(database),
            credentials,
            filepath,
        })
    }

    pub fn set_filepath(&mut self, filepath: Option<String>) -> Result<(), KdbxError> {
        self.filepath = filepath;
        Ok(())
    }

    pub fn save_file(&self, filepath: Option<String>) -> Result<(), KdbxError> {
        let file_path =
            filepath
                .as_ref()
                .or(self.filepath.as_ref())
                .ok_or(KdbxError::not_found(
                    "Cannot save database: no filepath was provided.",
                ))?;

        let bytes = self.save()?;

        atomic_write(file_path, &bytes)?;

        self.emit(KdbxEvent::Progress(KdbxProgress::WriteFile));

        Ok(())
    }

    pub fn save(&self) -> Result<Vec<u8>, KdbxError> {
        let db = self.database.read().unwrap();

        let mut buf = Vec::new();

        db.save(
            &mut buf,
            self.credentials.key.clone(),
            Some(&|step| {
                self.emit(KdbxEvent::Progress(KdbxProgress::from(step)));
            }),
        )?;

        Ok(buf)
    }

    pub fn to_xml(&self) -> Result<Vec<u8>, KdbxError> {
        let db = self.database.read().unwrap();

        Ok(db.to_xml()?)
    }

    fn emit(&self, event: KdbxEvent) {
        if let Some(sink) = &self.sink {
            let _ = sink.add(event);
        }
    }

    pub fn get_meta(&self) -> Result<Meta, KdbxError> {
        let db = self.database.read().unwrap();
        Ok(Meta::from(&db.meta))
    }

    pub fn get_update_meta(&self) -> Result<UpdateMeta, KdbxError> {
        let db = self.database.read().unwrap();
        Ok(UpdateMeta::from(&db.meta))
    }

    pub fn get_config(&self) -> Result<KdbxConfig, KdbxError> {
        let db = self.database.read().unwrap();
        Ok(KdbxConfig::from(&db.config))
    }

    pub fn get_statistics(&self) -> KdbxStatistics {
        KdbxStatistics::collect(&self.database.read().unwrap())
    }

    pub fn get_entries_by_uuid(
        &self,
        entries: Vec<(String, Option<i32>)>,
    ) -> Vec<(EntryData, Option<i32>)> {
        let db = self.database.read().unwrap();

        entries
            .into_iter()
            .filter_map(|(id, history_id)| {
                let id = uuid_by_str(&id).ok()?;
                let entry = db.entry(EntryId::from_uuid(id))?;

                if let Some(id) = history_id {
                    entry
                        .historical(id as u32)
                        .map(|item| (EntryData::convert(&item, Some(true)), Some(id)))
                } else {
                    Some((EntryData::convert(&entry, Some(true)), None))
                }
            })
            .collect()
    }

    pub fn get_entries(
        &self,
        sreach: Option<String>,
        group_id: Option<String>,
        ignore_group_config: Option<bool>,
        include_recycle: Option<bool>,
        case_sensitive: Option<bool>,
    ) -> Result<Vec<EntryData>, KdbxError> {
        let db = self.database.read().unwrap();

        let mut result: Vec<EntryData> = Vec::new();

        // 如果指定了具体的组,则获取组内的 entry
        // 并且忽略传入的 ignore_group_config, include_recycle 配置
        let specify_group = group_id.is_some();

        let ignore_group_config = if specify_group {
            true
        } else {
            ignore_group_config.unwrap_or(false)
        };

        let include_recycle = if specify_group {
            true
        } else {
            include_recycle.unwrap_or(false)
        };

        let sreach_parse = sreach.and_then(|input| {
            if input.trim().is_empty() {
                None
            } else {
                Some(SearchInputParse::from(
                    input,
                    !case_sensitive.unwrap_or(false),
                ))
            }
        });

        let group = if let Some(id) = group_id {
            db.group(GroupId::from_uuid(uuid_by_str(id.as_str())?))
                .ok_or(KdbxError::not_found(format!(
                    "Group with ID {id} not found"
                )))?
        } else {
            db.root()
        };

        let recycle_id = if !include_recycle {
            db.recycle_bin().map(|it| it.id())
        } else {
            None
        };

        let mut stack = vec![group.id()];

        while let Some(group_id) = stack.pop() {
            let group = db.group(group_id).unwrap();

            // 如果存在, 就排除掉回收站的
            if let Some(id) = recycle_id
                && group
                    .find_parent(None, |group| {
                        if group.id().uuid() == id.uuid() {
                            Some(true)
                        } else {
                            None
                        }
                    })
                    .is_some()
            {
                continue;
            }

            if let Some(sreach_parse) = &sreach_parse {
                if !ignore_group_config
                    && group.find_parent(Some(true), |group| group.enable_display) != Some(true)
                {
                    continue;
                }

                for entry in group.entries() {
                    if sreach_parse.is_match(&entry) {
                        result.push(EntryData::from(&entry));
                    }
                }
            } else {
                if !ignore_group_config
                    && group.find_parent(Some(true), |group| group.enable_display) != Some(true)
                {
                    continue;
                }

                result.extend(group.entries().map(|item| EntryData::from(&item)));
            }

            if !specify_group {
                stack.extend(group.group_ids());
            }
        }

        let zero = Times::epoch();

        result.sort_by(|a, b| {
            b.times
                .last_modification
                .as_ref()
                .or(b.times.creation.as_ref())
                .unwrap_or(&zero)
                .cmp(
                    a.times
                        .last_modification
                        .as_ref()
                        .or(a.times.creation.as_ref())
                        .unwrap_or(&zero),
                )
        });

        Ok(result)
    }

    pub fn get_entry(&self, id: String, history_id: Option<u32>) -> Result<EntryData, KdbxError> {
        let db = self.database.read().unwrap();
        let entry = db
            .entry(EntryId::from_uuid(uuid_by_str(id.as_str())?))
            .ok_or(KdbxError::not_found(format!(
                "Entry with ID {id} not found"
            )))?;

        if let Some(history_id) = history_id {
            if let Some(entry) = entry.historical(history_id) {
                return Ok(EntryData::from(&entry));
            }
            return Err(KdbxError::not_found(format!(
                "History entry with history_id {history_id:?} not found for entry with ID {id}"
            )));
        }

        Ok(EntryData::from(&entry))
    }

    pub fn get_auto_type_sequence(&self, id: String) -> Result<(EntryData, String), KdbxError> {
        let db = self.database.read().unwrap();
        let entry = db
            .entry(EntryId::from_uuid(uuid_by_str(id.as_str())?))
            .ok_or(KdbxError::not_found(format!(
                "Entry with ID {id} not found"
            )))?;

        let sequence = entry
            .autotype
            .as_ref()
            .and_then(|item| item.default_sequence.clone())
            .filter(|seq| !seq.is_empty())
            .or_else(|| {
                entry
                    .parent()
                    .find_parent(None, |group| group.default_autotype_sequence.clone())
            })
            .unwrap_or(DEFAULT_AUTO_TYPE_SEQUENCE.into());

        Ok((EntryData::from(&entry), sequence))
    }

    pub fn get_entry_historys(&self, id: String) -> Result<Vec<(u32, EntryData)>, KdbxError> {
        let db = self.database.read().unwrap();
        let entry = db
            .entry(EntryId::from_uuid(uuid_by_str(id.as_str())?))
            .ok_or(KdbxError::not_found(format!(
                "Entry with ID {id} not found"
            )))?;

        if let Some(history) = &entry.history {
            Ok(history
                .get_entries()
                .iter()
                .map(|(id, _)| (*id, EntryData::from(&entry.historical(*id).unwrap())))
                .collect())
        } else {
            Ok(vec![])
        }
    }

    pub fn get_attachment(&self, id: i32) -> Result<Vec<u8>, KdbxError> {
        let db = self.database.read().unwrap();
        if let Some(attach) = db.attachment(AttachmentId::new(id as usize)) {
            Ok(attach.get().clone())
        } else {
            Err(KdbxError::not_found(format!(
                "Attachment with ID {id} not found"
            )))
        }
    }

    pub fn get_custom_data(&self, key: String, id: Option<String>) -> Option<CustomDataItem> {
        let db = self.database.read().unwrap();

        if let Some(uuid) = id {
            if let Ok(uuid) = uuid_by_str(uuid.as_str()) {
                if let Some(entry) = db.entry(EntryId::from_uuid(uuid)) {
                    return entry.custom_data.get(&key).cloned();
                } else if let Some(group) = db.group(GroupId::from_uuid(uuid)) {
                    return group.custom_data.get(&key).cloned();
                }
            }
            None
        } else {
            db.meta.custom_data.get(&key).cloned()
        }
    }

    pub fn get_public_custom_data(&self, key: String) -> Option<VariantDictionaryValue> {
        let db = self.database.read().unwrap();

        db.config
            .public_custom_data
            .as_ref()
            .and_then(|var| var.get(&key).cloned())
    }

    pub fn get_groups(&self) -> Result<Vec<GroupData>, KdbxError> {
        let db = self.database.read().unwrap();

        let mut results = Vec::new();

        let root = db.root();

        results.push(GroupData::from(&root));

        fn expand<'a>(groups: impl Iterator<Item = GroupRef<'a>>, results: &mut Vec<GroupData>) {
            for item in groups {
                results.push(GroupData::from(&item));
                expand(item.groups(), results);
            }
        }

        expand(root.groups(), &mut results);

        Ok(results)
    }

    pub fn get_group(&self, id: String) -> Result<GroupData, KdbxError> {
        let db = self.database.read().unwrap();
        let group = db
            .group(GroupId::from_uuid(uuid_by_str(id.as_str())?))
            .ok_or(KdbxError::not_found(format!(
                "Entry with ID {id} not found"
            )))?;

        Ok(GroupData::from(&group))
    }

    pub fn get_recycle_items(&self) -> Result<(Vec<GroupData>, Vec<EntryData>), KdbxError> {
        let db = self.database.read().unwrap();

        if let Some(recycle) = db.recycle_bin() {
            Ok((
                recycle
                    .groups()
                    .map(|item| GroupData::from(&item))
                    .collect(),
                recycle
                    .entries()
                    .map(|item| EntryData::from(&item))
                    .collect(),
            ))
        } else {
            Ok((vec![], vec![]))
        }
    }

    #[frb(sync)]
    pub fn new_entry(&self) -> Result<EntryData, KdbxError> {
        let db = self.database.read().unwrap();
        Ok(EntryData::new(db.root().id().to_string()))
    }

    #[frb(sync)]
    pub fn new_group(&self) -> Result<GroupData, KdbxError> {
        let db = self.database.read().unwrap();
        Ok(GroupData::new(db.root().id().to_string()))
    }

    pub fn action(&self, action: KdbxAction) -> Result<(), KdbxError> {
        self.actions(vec![action])
    }

    pub fn actions(&self, actions: Vec<KdbxAction>) -> Result<(), KdbxError> {
        let mut db = self.database.write().unwrap();

        for action in actions {
            Self::impl_action(&mut db, action)?;
        }

        drop(db);

        self.save_file(None)?;

        Ok(())
    }

    fn impl_action(db: &mut Database, action: KdbxAction) -> Result<(), KdbxError> {
        match action {
            KdbxAction::UpdateEntry(entry_data) => {
                let uuid = EntryId::from_uuid(uuid_by_str(&entry_data.id)?);

                let group_uuid = GroupId::from_uuid(uuid_by_str(&entry_data.parent)?);

                // 验证组是否存在
                let _ = db.group(group_uuid).ok_or(KdbxError::not_found(format!(
                    "Destination group with ID {group_uuid} not found"
                )))?;

                if let Some(mut entry) = db.entry_mut(uuid) {
                    let mut entry = entry.track_changes();

                    if group_uuid != entry.parent_id() {
                        entry.move_to(group_uuid)?;
                    }

                    entry.fields = entry_data
                        .fields
                        .into_iter()
                        .map(|(key, value)| (key, value.get()))
                        .collect();

                    entry.autotype = entry_data.autotype;
                    entry.tags = entry_data.tags;

                    entry.times.expiry = entry_data.times.expiry;
                    entry.times.expires = entry_data.times.expires;
                    entry.times.usage_count = entry_data.times.usage_count;

                    entry
                        .custom_data
                        .retain(|key, _| entry_data.custom_data.contains_key(key));
                    for (key, value) in entry_data.custom_data {
                        if let Some(value) = value {
                            entry.custom_data.insert(
                                key,
                                CustomDataItem {
                                    value: Some(value),
                                    last_modification_time: Some(Times::now()),
                                },
                            );
                        }
                    }

                    if let Some(icon) = entry_data.icon {
                        match icon {
                            KdbxIcon::BuiltIn(id) => {
                                entry.set_icon_builtin(id as usize);
                            }
                            KdbxIcon::Custom(id, items) => {
                                if let Some(data) = items {
                                    entry.set_icon_custom_new(data);
                                } else {
                                    entry.set_icon_custom(CustomIconId::from_uuid(uuid_by_str(
                                        &id,
                                    )?))?;
                                }
                            }
                        }
                    } else {
                        entry.set_icon_none();
                    }

                    entry.foreground_color = entry_data.foreground_color;
                    entry.background_color = entry_data.background_color;
                    entry.override_url = entry_data.override_url;
                    entry.quality_check = entry_data.quality_check;

                    {
                        let mut entry_mut = entry.as_mut();

                        let new_names: HashSet<_> = entry_data
                            .attachments
                            .iter()
                            .map(|item| &item.name)
                            .collect();

                        let remove_names: Vec<_> = entry_mut
                            .attachments
                            .keys()
                            .filter(|item| !new_names.contains(item))
                            .cloned()
                            .collect();

                        for item in remove_names {
                            entry_mut.remove_attachment_by_name(&item);
                        }

                        for item in entry_data.attachments {
                            if let Some(data) = item.data {
                                if let Some(mut attach) =
                                    entry_mut.attachment_mut(AttachmentId::new(item.id as usize))
                                {
                                    attach.data = Value::unprotected(data);
                                } else {
                                    entry_mut.add_attachment(item.name, Value::unprotected(data));
                                }
                            }
                        }
                    }

                    entry.times.last_modification = Some(Times::now())
                } else {
                    let mut group =
                        db.group_mut(group_uuid)
                            .ok_or(KdbxError::not_found(format!(
                                "Destination group with ID {group_uuid} not found"
                            )))?;

                    let mut entry = group.add_entry_with_id(uuid)?;

                    entry.fields = entry_data
                        .fields
                        .into_iter()
                        .map(|(key, value)| (key, value.get()))
                        .collect();

                    entry.autotype = entry_data.autotype;
                    entry.tags = entry_data.tags;

                    entry.times.expiry = entry_data.times.expiry;
                    entry.times.expires = entry_data.times.expires;
                    entry.times.usage_count = entry_data.times.usage_count;

                    for (key, value) in entry_data.custom_data {
                        if let Some(value) = value {
                            entry.custom_data.insert(
                                key,
                                CustomDataItem {
                                    value: Some(value),
                                    last_modification_time: Some(Times::now()),
                                },
                            );
                        }
                    }

                    if let Some(icon) = entry_data.icon {
                        match icon {
                            KdbxIcon::BuiltIn(id) => {
                                entry.set_icon_builtin(id as usize);
                            }
                            KdbxIcon::Custom(id, items) => {
                                if let Some(data) = items {
                                    entry.set_icon_custom_new(data);
                                } else {
                                    entry.set_icon_custom(CustomIconId::from_uuid(uuid_by_str(
                                        &id,
                                    )?))?;
                                }
                            }
                        }
                    }

                    entry.foreground_color = entry_data.foreground_color;
                    entry.background_color = entry_data.background_color;
                    entry.override_url = entry_data.override_url;
                    entry.quality_check = entry_data.quality_check;

                    for item in entry_data.attachments {
                        if let Some(data) = item.data {
                            if let Some(mut attach) =
                                entry.attachment_mut(AttachmentId::new(item.id as usize))
                            {
                                attach.data = Value::unprotected(data);
                            } else {
                                entry.add_attachment(item.name, Value::unprotected(data));
                            }
                        }
                    }
                }
            }
            KdbxAction::UpdateGroup(group_data) => {
                let uuid = GroupId::from_uuid(uuid_by_str(&group_data.id)?);

                let parent = if let Some(parent) = &group_data.parent {
                    Some(GroupId::from_uuid(uuid_by_str(parent)?))
                } else {
                    None
                };

                if let Some(mut group) = db.group_mut(uuid) {
                    match parent {
                        Some(new_parent_id) if group.parent_id() != parent => {
                            group.move_to(new_parent_id)?;
                            group.times.location_changed = Some(Times::now());
                        }
                        _ => (),
                    }

                    group.name = group_data.name;
                    group.notes = group_data.notes;
                    group.tags = group_data.tags;

                    if let Some(icon) = group_data.icon {
                        match icon {
                            KdbxIcon::BuiltIn(id) => {
                                group.set_icon_builtin(id as usize);
                            }
                            KdbxIcon::Custom(id, items) => {
                                if let Some(data) = items {
                                    group.set_icon_custom_new(data);
                                } else {
                                    group.set_icon_custom(CustomIconId::from_uuid(uuid_by_str(
                                        &id,
                                    )?))?;
                                }
                            }
                        }
                    } else {
                        group.set_icon_none();
                    }

                    group.times.expiry = group_data.times.expiry;
                    group.times.expires = group_data.times.expires;
                    group.times.usage_count = group_data.times.usage_count;

                    group
                        .custom_data
                        .retain(|key, _| group_data.custom_data.contains_key(key));
                    for (key, value) in group_data.custom_data {
                        if let Some(value) = value {
                            group.custom_data.insert(
                                key,
                                CustomDataItem {
                                    value: Some(value),
                                    last_modification_time: Some(Times::now()),
                                },
                            );
                        }
                    }

                    group.is_expanded = group_data.is_expanded;
                    group.default_autotype_sequence = group_data.default_autotype_sequence;
                    group.enable_autotype = group_data.enable_autotype;
                    group.enable_searching = group_data.enable_searching;
                    group.enable_display = group_data.enable_display;
                    group.last_top_visible_entry = match group_data.last_top_visible_entry {
                        Some(id) => Some(EntryId::from_uuid(uuid_by_str(&id)?)),
                        _ => None,
                    };

                    group.previous_parent_group = match group_data.previous_parent_group {
                        Some(id) => Some(GroupId::from_uuid(uuid_by_str(&id)?)),
                        _ => None,
                    };
                    group.times.last_modification = Some(Times::now())
                } else {
                    let mut parent_group = match parent {
                        Some(id) => db.group_mut(id).ok_or(KdbxError::not_found(format!(
                            "Destination group with ID {id} not found"
                        )))?,
                        None => db.root_mut(),
                    };

                    let mut group = parent_group.add_group_with_id(uuid)?;

                    group.name = group_data.name;
                    group.notes = group_data.notes;
                    group.tags = group_data.tags;

                    if let Some(icon) = group_data.icon {
                        match icon {
                            KdbxIcon::BuiltIn(id) => {
                                group.set_icon_builtin(id as usize);
                            }
                            KdbxIcon::Custom(id, items) => {
                                if let Some(data) = items {
                                    group.set_icon_custom_new(data);
                                } else {
                                    group.set_icon_custom(CustomIconId::from_uuid(uuid_by_str(
                                        &id,
                                    )?))?;
                                }
                            }
                        }
                    }

                    group.times.expiry = group_data.times.expiry;
                    group.times.expires = group_data.times.expires;
                    group.times.usage_count = group_data.times.usage_count;

                    for (key, value) in group_data.custom_data {
                        if let Some(value) = value {
                            group.custom_data.insert(
                                key,
                                CustomDataItem {
                                    value: Some(value),
                                    last_modification_time: Some(Times::now()),
                                },
                            );
                        }
                    }

                    group.is_expanded = group_data.is_expanded;
                    group.default_autotype_sequence = group_data.default_autotype_sequence;
                    group.enable_autotype = group_data.enable_autotype;
                    group.enable_searching = group_data.enable_searching;
                    group.enable_display = group_data.enable_display;
                    group.last_top_visible_entry = match group_data.last_top_visible_entry {
                        Some(id) => Some(EntryId::from_uuid(uuid_by_str(&id)?)),
                        _ => None,
                    };

                    group.previous_parent_group = match group_data.previous_parent_group {
                        Some(id) => Some(GroupId::from_uuid(uuid_by_str(&id)?)),
                        _ => None,
                    };
                }
            }
            KdbxAction::UpdateMeta(meta) => {
                if db.meta.database_name != meta.database_name {
                    db.meta.database_name = meta.database_name;
                    db.meta.database_name_changed = Some(Times::now());
                }

                if db.meta.database_description != meta.database_description {
                    db.meta.database_description = meta.database_description;
                    db.meta.database_description_changed = Some(Times::now());
                }

                if db.meta.default_username != meta.default_username {
                    db.meta.default_username = meta.default_username;
                    db.meta.default_username_changed = Some(Times::now());
                }

                let maintenance_history_days = meta.maintenance_history_days.map(|v| v as usize);
                if db.meta.maintenance_history_days != maintenance_history_days {
                    db.meta.maintenance_history_days = maintenance_history_days;
                    db.meta.set_custom_time_changed(
                        CUSTOM_MAINTENANCE_HISTORY_DAYS_CHANGED,
                        Times::now(),
                    );
                }

                if db.meta.color != meta.color {
                    db.meta.color = meta.color;
                    db.meta
                        .set_custom_time_changed(CUSTOM_COLOR_CHANGED, Times::now());
                }

                if db.meta.master_key_change_rec != meta.master_key_change_rec {
                    db.meta.master_key_change_rec = meta.master_key_change_rec;
                    db.meta.set_custom_time_changed(
                        CUSTOM_MASTER_KEY_CHANGE_REC_CHANGED,
                        Times::now(),
                    );
                }

                if db.meta.memory_protection != meta.memory_protection {
                    db.meta.memory_protection = meta.memory_protection;
                    db.meta
                        .set_custom_time_changed(CUSTOM_MEMORY_PROTECTION_CHANGED, Times::now());
                }

                if db.meta.master_key_change_force != meta.master_key_change_force {
                    db.meta.master_key_change_force = meta.master_key_change_force;
                    db.meta.set_custom_time_changed(
                        CUSTOM_MASTER_KEY_CHANGE_FORCE_CHANGED,
                        Times::now(),
                    );
                }

                let entry_templates_group = meta
                    .entry_templates_group
                    .and_then(|item| uuid_by_str(&item).ok());
                if db.meta.entry_templates_group != entry_templates_group {
                    db.meta.entry_templates_group = entry_templates_group;
                    db.meta.entry_templates_group_changed = Some(Times::now());
                }

                let last_selected_group = meta
                    .last_selected_group
                    .and_then(|item| uuid_by_str(&item).ok());
                if db.meta.last_selected_group != last_selected_group {
                    db.meta.last_selected_group = last_selected_group;
                }

                let last_top_visible_group = meta
                    .last_top_visible_group
                    .and_then(|item| uuid_by_str(&item).ok());
                if db.meta.last_top_visible_group != last_top_visible_group {
                    db.meta.last_top_visible_group = last_top_visible_group;
                }

                if db.meta.history_max_items != meta.history_max_items {
                    db.meta.history_max_items = meta.history_max_items;
                    db.meta
                        .set_custom_time_changed(CUSTOM_HISTORY_MAX_ITEMS_CHANGED, Times::now());
                }

                if db.meta.history_max_size != meta.history_max_size {
                    db.meta.history_max_size = meta.history_max_size;
                    db.meta
                        .set_custom_time_changed(CUSTOM_HISTORY_MAX_SIZE_CHANGED, Times::now());
                }

                db.meta.settings_changed = Some(Times::now());
            }
            KdbxAction::UpdateMetaCustomData(hash_map) => {
                for (key, value) in hash_map {
                    if let Some(value) = value {
                        db.meta.custom_data.insert(
                            key,
                            CustomDataItem {
                                value: Some(value),
                                last_modification_time: Some(Times::now()),
                            },
                        );
                    } else if db.meta.custom_data.contains_key(&key) {
                        db.meta.custom_data.shift_remove(&key);
                    }
                }
            }
            KdbxAction::UpdateConfig {
                outer_cipher_config,
                compression_config,
                inner_cipher_config,
                kdf_config,
            } => {
                if outer_cipher_config.is_some()
                    || compression_config.is_some()
                    || inner_cipher_config.is_some()
                    || kdf_config.is_some()
                {
                    if let Some(config) = outer_cipher_config {
                        db.config.outer_cipher_config = config;
                    }

                    if let Some(config) = compression_config {
                        db.config.compression_config = config;
                    }

                    if let Some(config) = inner_cipher_config {
                        db.config.inner_cipher_config = config;
                    }

                    if let Some(config) = kdf_config {
                        db.config.kdf_config = config.into();
                    }
                    db.meta.settings_changed = Some(Times::now());
                    db.meta
                        .set_custom_time_changed(CUSTOM_DATABASE_CONFIG_CHANGED, Times::now());
                }
            }
            KdbxAction::Move2Trash(items) => {
                Self::enable_recyclebin(db);

                let recyclebin_id = db
                    .meta
                    .recyclebin_uuid
                    .map(GroupId::from_uuid)
                    .expect("Unexpected recyclebin uuid is None");

                let mut ids: Vec<Uuid> = Vec::with_capacity(items.len());

                for id in items {
                    ids.push(uuid_by_str(&id)?);
                }

                for uuid in ids {
                    if let Some(mut entry) = db.entry_mut(EntryId::from_uuid(uuid)) {
                        entry.track_changes().move_to(recyclebin_id)?;
                    } else if let Some(mut group) = db.group_mut(GroupId::from_uuid(uuid)) {
                        group.track_changes().move_to(recyclebin_id)?;
                    } else {
                        warn!(
                            "Cannot move entry or group with ID {uuid} to recycle bin because it does not exist in the database."
                        );
                    }
                }
            }
            KdbxAction::Delete(items) => {
                let mut ids: Vec<Uuid> = Vec::with_capacity(items.len());

                for id in items {
                    ids.push(uuid_by_str(&id)?);
                }

                for uuid in ids {
                    if let Some(mut entry) = db.entry_mut(EntryId::from_uuid(uuid)) {
                        entry.track_changes().remove();
                    } else if let Some(mut group) = db.group_mut(GroupId::from_uuid(uuid)) {
                        group.track_changes().remove()?;
                    } else {
                        warn!(
                            "Cannot delete entry or group with ID {uuid} because it does not exist in the database."
                        );
                    }
                }
            }
            KdbxAction::Restore(items) => {
                let root_id = db.root_id();

                let mut recycle = db
                    .recycle_bin_mut()
                    .ok_or(KdbxError::not_found("Recycle bin has not been created yet"))?;

                let mut ids: Vec<Uuid> = Vec::with_capacity(items.len());

                for id in items {
                    ids.push(uuid_by_str(&id)?);
                }

                // TODO! 效验组移动到组是否合法的
                for uuid in ids {
                    if let Some(mut entry) = recycle.entry_mut(EntryId::from_uuid(uuid)) {
                        let group_id = entry.previous_parent_group.unwrap_or(root_id);
                        entry.track_changes().move_to(group_id)?;
                    } else if let Some(mut group) = recycle.group_mut(GroupId::from_uuid(uuid)) {
                        let group_id = group.previous_parent_group.unwrap_or(root_id);
                        group.track_changes().move_to(group_id)?;
                    } else {
                        warn!(
                            "Cannot restore entry or group with ID {uuid} because it does not exist in the recycle bin."
                        );
                    }
                }
            }
            KdbxAction::Move2Group { from, to } => {
                let group_id = db
                    .group(GroupId::from_uuid(uuid_by_str(to.as_str())?))
                    .ok_or(KdbxError::not_found(format!(
                        "Entry with ID {to} not found"
                    )))?
                    .id();

                let mut ids: Vec<Uuid> = Vec::with_capacity(from.len());

                for id in from {
                    ids.push(uuid_by_str(&id)?);
                }

                // TODO! 效验组移动到组是否合法的
                for uuid in ids {
                    if let Some(mut entry) = db.entry_mut(EntryId::from_uuid(uuid)) {
                        entry.track_changes().move_to(group_id)?;
                    } else if let Some(mut group) = db.group_mut(GroupId::from_uuid(uuid)) {
                        group.track_changes().move_to(group_id)?;
                    } else {
                        warn!(
                            "Cannot move entry or group with ID {uuid} to recycle bin because it does not exist in the database."
                        );
                    }
                }
            }
            KdbxAction::ImportEntry { items, to } => {
                let mut group = match to {
                    Some(id) => db.group_mut(GroupId::from_uuid(uuid_by_str(&id)?)).ok_or(
                        KdbxError::not_found(format!("Destination group with ID {id} not found")),
                    )?,
                    None => db.root_mut(),
                };

                for item in items {
                    let mut entry = group.add_entry();
                    entry.fields = item
                        .into_iter()
                        .map(|(key, value)| (key, Value::unprotected(value)))
                        .collect();
                }
            }
            UpdateSyncEntry(entry_data) => {
                if let Some(entry) = entry_data {
                    Self::impl_action(
                        db,
                        KdbxAction::UpdateMetaCustomData(HashMap::from([(
                            CUSTOM_DATA_SYNC_UUID.to_string(),
                            Some(CustomDataValue::Binary(
                                uuid_by_str(&entry.id)?.as_bytes().to_vec(),
                            )), // 使用二进制向下兼容 自动系列化为base64
                        )])),
                    )?;
                    Self::impl_action(db, KdbxAction::UpdateEntry(entry))?;
                } else {
                    Self::impl_action(
                        db,
                        KdbxAction::UpdateMetaCustomData(HashMap::from([(
                            CUSTOM_DATA_SYNC_UUID.to_string(),
                            None,
                        )])),
                    )?;
                }
            }
        }
        Ok(())
    }

    pub fn modify_password(&mut self, credentials: Credentials) -> Result<(), KdbxError> {
        let mut db = self.database.write().unwrap();

        let _ = std::mem::replace(&mut self.credentials, credentials);
        db.meta.master_key_changed = Some(Times::now());

        drop(db);

        self.save_file(None)?;
        Ok(())
    }

    pub fn verify_credentials(&self, credentials: Credentials) -> Result<bool, KdbxError> {
        let a = credentials.get_composite_key()?;
        let b = self.credentials.get_composite_key()?;
        Ok(a == b)
    }

    #[frb(sync)]
    pub fn get_composite_key(&self) -> Result<Vec<u8>, KdbxError> {
        self.credentials.get_composite_key()
    }

    pub fn merge(&mut self, kdbx: Kdbx) -> Result<MergeLog, KdbxError> {
        let mut dest_db = self.database.write().unwrap();
        let source_db = kdbx.database.read().unwrap();

        if dest_db.root_id() != source_db.root_id() {
            return Err(KdbxError::merge(
                "Root groups of source and dest file do not match.",
            ));
        }

        let merge_log = MergeLog::from(dest_db.merge(&source_db)?);

        if merge_log.events.iter().any(|item| {
            matches!(
                item.target,
                MergeEventTarget::Meta(MetaField::MasterKeyChanged)
            )
        }) {
            let _ = std::mem::replace(&mut self.credentials, kdbx.credentials.clone());
        }

        drop(dest_db);

        self.save_file(None)?;

        Ok(merge_log)
    }

    pub fn summary(&self) -> Result<(FieldSummary, Meta, Vec<GroupData>), KdbxError> {
        let db = self.database.read().unwrap();

        Ok((
            FieldSummary::from(&db),
            Meta::from(&db.meta),
            self.get_groups()?,
        ))
    }

    pub fn autofill_search(
        &self,
        metadata: AutofillMetadata,
        entry_id: Option<String>,
    ) -> Result<AutofillDataset, KdbxError> {
        let db = self.database.read().unwrap();

        let mut datasets: Vec<HashMap<String, Option<String>>> = Vec::new();

        fn to_autofill_dataset(
            item: EntryRef<'_>,
            metadata: &AutofillMetadata,
        ) -> HashMap<String, Option<String>> {
            fn get_option_string(value: Option<&Value<String>>) -> Option<String> {
                value.and_then(|item| {
                    if item.is_empty() {
                        None
                    } else {
                        Some(item.get().clone())
                    }
                })
            }

            let title = get_option_string(item.fields.get(KEY_TITLE));
            let email = get_option_string(item.fields.get(KEY_EMAIL));
            let user = get_option_string(item.fields.get(KEY_USER_NAME));

            let mut dataset = HashMap::from([
                (AUTOFILL_FIELD_ID.to_string(), Some(item.id().to_string())),
                (AUTOFILL_FIELD_LABEL.to_string(), title.or(user.clone())),
                (
                    AUTOFILL_FIELD_USERNAME.to_string(),
                    if metadata.field_types.contains(AUTOFILL_FIELD_EMAIL) {
                        email.clone().or(user.clone())
                    } else {
                        user.clone().or(email.clone())
                    },
                ),
                (
                    AUTOFILL_FIELD_EMAIL.to_string(),
                    if metadata.field_types.contains(AUTOFILL_FIELD_EMAIL) {
                        email.or(user)
                    } else {
                        user
                    },
                ),
                (
                    "__icon_url__".to_string(),
                    get_option_string(item.fields.get(KEY_URL)),
                ),
            ]);

            match item.icon() {
                Some(keepass::db::Icon::BuiltIn(id)) => {
                    dataset.insert("__icon_builtin__".to_string(), Some(id.to_string()));
                }
                Some(keepass::db::Icon::Custom(id)) => {
                    dataset.insert("__icon_custom__".to_string(), Some(id.uuid().to_string()));
                }
                _ => {}
            }

            if metadata.field_types.contains(AUTOFILL_FIELD_PASSWORD) {
                dataset.insert(
                    AUTOFILL_FIELD_PASSWORD.to_string(),
                    get_option_string(item.fields.get(KEY_PASSWORD)),
                );
            }

            if metadata.field_types.contains(AUTOFILL_FIELD_OTP) {
                dataset.insert(
                    AUTOFILL_FIELD_OTP.to_string(),
                    match item.get_otp() {
                        Ok(otp) => otp.value_now().map(|item| item.code).ok(),
                        _ => None,
                    },
                );
            }

            dataset
        }

        if let Some(uuid) = entry_id {
            if let Some(item) = db.entry(EntryId::from_uuid(uuid_by_str(&uuid)?)) {
                datasets.push(to_autofill_dataset(item, &metadata));
            }

            return Ok(AutofillDataset {
                unlock: Some(true),
                manual: Some(true),
                message: None,
                data: Some(datasets),
            });
        }

        let domain = metadata
            .web_domain
            .as_ref()
            .map(|item| simple_to_domain(item));

        for item in db.iter_all_entries() {
            // TODO! 是否跳过回收站

            let match_app = item
                .fields
                .get(SPECIAL_KEY_AUTO_FILL_PACKAGE_NAME)
                .zip(metadata.package_name.as_ref())
                .map(|(a, b)| a.get() == b)
                .unwrap_or(false);

            let match_domain = if let Some(domain) = &domain {
                contains_domain(
                    domain,
                    [KEY_URL, KEY_URL1, KEY_URL2, KEY_URL3, KEY_URL4, KEY_URL5]
                        .iter()
                        .filter_map(|&key| item.fields.get(key).map(|item| item.get().as_ref()))
                        .collect(),
                )
            } else {
                false
            };

            if match_app || match_domain {
                datasets.push(to_autofill_dataset(item, &metadata));
            }
        }

        Ok(AutofillDataset {
            unlock: Some(true),
            manual: None,
            message: None,
            data: Some(datasets),
        })
    }
}

impl Drop for Kdbx {
    fn drop(&mut self) {
        info!("kdbx close");
    }
}

#[frb]
pub enum KdbxAction {
    UpdateEntry(EntryData),
    UpdateGroup(GroupData),
    UpdateMeta(UpdateMeta),
    UpdateMetaCustomData(HashMap<String, Option<CustomDataValue>>),
    UpdateConfig {
        outer_cipher_config: Option<OuterCipherConfig>,
        compression_config: Option<CompressionConfig>,
        inner_cipher_config: Option<InnerCipherConfig>,
        kdf_config: Option<KdfConfig>,
    },
    Move2Trash(Vec<String>),
    Delete(Vec<String>),
    Restore(Vec<String>),
    Move2Group {
        from: Vec<String>,
        to: String,
    },
    ImportEntry {
        items: Vec<HashMap<String, String>>,
        to: Option<String>,
    },
    UpdateSyncEntry(Option<EntryData>),
}

#[frb(dart_code = r#"
  FieldValue? getField(String key) {
    for (final (k, v) in fields) {
      if (key == k) {
        return v;
      }
    }
    return null;
  }

  void setField(String key, FieldValue value) {
    final index = fields.indexWhere((item) => item.$1 == key);
    if (index > -1) {
      fields[index] = (key, value);
    } else {
      fields.add((key, value));
    }
  }

  void removeField(String key) {
    final index = fields.indexWhere((item) => item.$1 == key);
    if (index > -1) {
      fields.removeAt(index);
    }
  }
"#)]
#[derive(Clone)]
pub struct EntryData {
    pub id: String,
    #[frb(non_final)]
    pub parent: String,
    pub fields: Vec<(String, FieldValue)>,
    #[frb(non_final)]
    pub autotype: Option<AutoType>,
    pub tags: Vec<String>,
    pub times: Times,
    pub custom_data: HashMap<String, Option<CustomDataValue>>,
    #[frb(non_final)]
    pub icon: Option<KdbxIcon>,
    #[frb(non_final)]
    pub foreground_color: Option<Color>,
    #[frb(non_final)]
    pub background_color: Option<Color>,
    #[frb(non_final)]
    pub override_url: Option<String>,
    #[frb(non_final)]
    pub quality_check: bool,
    #[frb(non_final)]
    pub previous_parent_group: Option<String>,
    pub attachments: Vec<Attachment>,
}

impl EntryData {
    #[frb(sync)]
    pub fn clone(&self) -> Self {
        let mut new_entry = Clone::clone(self);
        new_entry.id = EntryId::new().to_string();
        new_entry
    }

    #[frb(sync)]
    pub fn new(parent: String) -> Self {
        Self {
            id: EntryId::new().to_string(),
            parent,
            fields: Vec::new(),
            autotype: None,
            tags: Vec::new(),
            times: Times::new(),
            custom_data: HashMap::new(),
            icon: Some(KdbxIcon::BuiltIn(0)),
            foreground_color: None,
            background_color: None,
            override_url: None,
            quality_check: true,
            previous_parent_group: None,
            attachments: Vec::new(),
        }
    }

    #[frb(ignore)]
    fn convert(value: &EntryRef<'_>, exclude_protection_field: Option<bool>) -> Self {
        let exclude_protection_field = exclude_protection_field.unwrap_or(false);
        Self {
            id: value.id().to_string(),
            parent: value.parent().id().to_string(),
            fields: value
                .fields
                .iter()
                .filter_map(|(key, value)| {
                    if exclude_protection_field && value.is_protected() {
                        None
                    } else {
                        Some((key.clone(), FieldValue::from(value)))
                    }
                })
                .collect(),
            autotype: value.autotype.clone(),
            tags: value.tags.clone(),
            times: value.times.clone(),
            custom_data: value
                .custom_data
                .iter()
                .map(|(key, _)| (key.clone(), None))
                .collect(),
            icon: value.icon().map(KdbxIcon::from),
            foreground_color: value.foreground_color.clone(),
            background_color: value.background_color.clone(),
            override_url: value.override_url.clone(),
            quality_check: value.quality_check,
            previous_parent_group: value
                .previous_parent_group
                .map(|id: GroupId| id.to_string()),
            attachments: value
                .attachments
                .iter()
                .map(|(name, id)| {
                    let attach = value.database().attachment(*id).unwrap();
                    let data = attach.data.get();

                    Attachment {
                        id: id.id() as i32,
                        name: name.clone(),
                        size: data.len() as i32,
                        data: None,
                        file_type: Attachment::get_file_type(data),
                    }
                })
                .collect(),
        }
    }
}

impl From<&EntryRef<'_>> for EntryData {
    fn from(value: &EntryRef<'_>) -> Self {
        Self::convert(value, None)
    }
}

#[frb(dart_code = r#"
  import 'dart:convert';
  import 'dart:math';

  static Uint8List _transformXor(Uint8List a, Uint8List b) {
    assert(a.length == b.length);
    final ret = Uint8List(a.length);
    for (var i = 0; i < a.length; i++) {
      ret[i] = a[i] ^ b[i];
    }
    return ret;
  }

  static final _random = Random.secure();

  static Uint8List _randomBytes(int length) {
    return Uint8List.fromList(
        List.generate(length, (i) => _random.nextInt(0xff)));
  }


  factory FieldValue.protected(String value) {
    final valueBytes = utf8.encode(value);
    final salt = _randomBytes(valueBytes.length);

    return FieldValue.raw(value:_transformXor(valueBytes, salt), salt:salt);
  }

  factory FieldValue.plaintext(String value) {
    return FieldValue.raw(value:utf8.encode(value));
  }

  String get() {
    return utf8.decode(salt != null ? _transformXor(value, salt!) : value);
  }

"#)]
#[derive(Clone)]
pub struct FieldValue {
    pub value: Vec<u8>,
    pub salt: Option<Vec<u8>>,
}

#[frb]
impl FieldValue {
    #[frb(sync)]
    pub fn new(value: String, protected: Option<bool>) -> Self {
        let mut value = value.into_bytes();
        let mut salt: Option<Vec<u8>> = None;

        if protected == Some(true) {
            let s = random_bytes(value.len());
            let v = transform_xor(&value, &s);

            value.zeroize();

            value = v;
            salt = Some(s);
        }

        Self { value, salt }
    }

    fn get(self) -> Value<String> {
        if let Some(salt) = self.salt {
            Value::protected(unsafe {
                String::from_utf8_unchecked(transform_xor(&self.value, &salt))
            })
        } else {
            Value::unprotected(unsafe { String::from_utf8_unchecked(self.value) })
        }
    }
}

impl From<&Value<String>> for FieldValue {
    fn from(value: &Value<String>) -> Self {
        FieldValue::new(value.get().clone(), Some(value.is_protected()))
    }
}

#[frb]
#[derive(Clone)]
pub struct GroupData {
    pub id: String,
    #[frb(non_final)]
    pub parent: Option<String>,
    #[frb(non_final)]
    pub name: String,
    #[frb(non_final)]
    pub notes: Option<String>,
    pub tags: Vec<String>,
    #[frb(non_final)]
    pub icon: Option<KdbxIcon>,
    pub times: Times,
    pub custom_data: HashMap<String, Option<CustomDataValue>>,
    #[frb(non_final)]
    pub is_expanded: bool,
    #[frb(non_final)]
    pub default_autotype_sequence: Option<String>,
    #[frb(non_final)]
    pub enable_autotype: Option<bool>,
    #[frb(non_final)]
    pub enable_searching: Option<bool>,
    #[frb(non_final)]
    pub enable_display: Option<bool>,
    #[frb(non_final)]
    pub last_top_visible_entry: Option<String>,
    #[frb(non_final)]
    pub previous_parent_group: Option<String>,

    pub is_recycle_bin: bool,
}

impl GroupData {
    #[frb(sync)]
    pub fn new(parent: String) -> Self {
        Self {
            id: GroupId::new().to_string(),
            parent: Some(parent),
            name: String::new(),
            notes: None,
            tags: Vec::new(),
            icon: Some(KdbxIcon::BuiltIn(48)),
            times: Times::new(),
            custom_data: HashMap::new(),
            is_expanded: true,
            default_autotype_sequence: None,
            enable_autotype: None,
            enable_searching: None,
            enable_display: None,
            last_top_visible_entry: None,
            previous_parent_group: None,
            is_recycle_bin: false,
        }
    }
}

impl From<&GroupRef<'_>> for GroupData {
    fn from(value: &GroupRef<'_>) -> Self {
        Self {
            id: value.id().to_string(),
            parent: value.parent().map(|group| group.id().to_string()),
            name: value.name.clone(),
            notes: value.notes.clone(),
            tags: value.tags.clone(),
            icon: value.icon().map(KdbxIcon::from),
            times: value.times.clone(),
            custom_data: value
                .custom_data
                .iter()
                .map(|(key, _)| (key.clone(), None))
                .collect(),
            is_expanded: value.is_expanded,
            default_autotype_sequence: value.default_autotype_sequence.clone(),
            enable_autotype: value.enable_autotype,
            enable_searching: value.enable_searching,
            enable_display: value.enable_display,
            last_top_visible_entry: value.last_top_visible_entry.map(|id| id.to_string()),
            previous_parent_group: value.previous_parent_group.map(|id| id.to_string()),
            is_recycle_bin: value.database().meta.recyclebin_uuid == Some(value.id().uuid()),
        }
    }
}

#[frb]
#[derive(Clone)]
pub struct UpdateMeta {
    #[frb(non_final)]
    pub database_name: Option<String>,
    #[frb(non_final)]
    pub database_description: Option<String>,
    #[frb(non_final)]
    pub default_username: Option<String>,
    #[frb(type_64bit_int, non_final)]
    pub maintenance_history_days: Option<isize>,
    #[frb(non_final)]
    pub color: Option<Color>,
    #[frb(type_64bit_int, non_final)]
    pub master_key_change_rec: Option<isize>,
    #[frb(type_64bit_int, non_final)]
    pub master_key_change_force: Option<isize>,
    #[frb(non_final)]
    pub memory_protection: Option<MemoryProtection>,
    #[frb(non_final)]
    pub entry_templates_group: Option<String>,
    #[frb(non_final)]
    pub last_selected_group: Option<String>,
    #[frb(non_final)]
    pub last_top_visible_group: Option<String>,
    #[frb(type_64bit_int, non_final)]
    pub history_max_items: Option<isize>,
    #[frb(type_64bit_int, non_final)]
    pub history_max_size: Option<isize>,
}

impl From<&keepass::db::Meta> for UpdateMeta {
    fn from(value: &keepass::db::Meta) -> Self {
        Self {
            database_name: value.database_name.clone(),
            database_description: value.database_description.clone(),
            default_username: value.default_username.clone(),
            maintenance_history_days: value.maintenance_history_days.map(|v| v as isize),
            color: value.color.clone(),
            master_key_change_rec: value.master_key_change_rec,
            master_key_change_force: value.master_key_change_force,
            memory_protection: value.memory_protection.clone(),
            entry_templates_group: value.entry_templates_group.map(|id| id.to_string()),
            last_selected_group: value.last_selected_group.map(|id| id.to_string()),
            last_top_visible_group: value.last_top_visible_group.map(|id| id.to_string()),
            history_max_items: value.history_max_items,
            history_max_size: value.history_max_size,
        }
    }
}

impl From<Meta> for UpdateMeta {
    fn from(value: Meta) -> Self {
        Self {
            database_name: value.database_name,
            database_description: value.database_description,
            default_username: value.default_username,
            maintenance_history_days: value.maintenance_history_days,
            color: value.color,
            master_key_change_rec: value.master_key_change_rec,
            master_key_change_force: value.master_key_change_force,
            memory_protection: value.memory_protection,
            entry_templates_group: value.entry_templates_group,
            last_selected_group: value.last_selected_group,
            last_top_visible_group: value.last_top_visible_group,
            history_max_items: value.history_max_items,
            history_max_size: value.history_max_size,
        }
    }
}

#[frb]
#[derive(Clone)]
pub struct Meta {
    pub generator: Option<String>,
    pub database_name: Option<String>,
    pub database_name_changed: Option<NaiveDateTime>,
    pub database_description: Option<String>,
    pub database_description_changed: Option<NaiveDateTime>,
    pub default_username: Option<String>,
    pub default_username_changed: Option<NaiveDateTime>,
    #[frb(type_64bit_int)]
    pub maintenance_history_days: Option<isize>,
    pub color: Option<Color>,
    pub master_key_changed: Option<NaiveDateTime>,
    #[frb(type_64bit_int)]
    pub master_key_change_rec: Option<isize>,
    #[frb(type_64bit_int)]
    pub master_key_change_force: Option<isize>,
    pub memory_protection: Option<MemoryProtection>,
    pub recyclebin_enabled: Option<bool>,
    pub recyclebin_uuid: Option<String>,
    pub recyclebin_changed: Option<NaiveDateTime>,
    pub entry_templates_group: Option<String>,
    pub entry_templates_group_changed: Option<NaiveDateTime>,
    pub last_selected_group: Option<String>,
    pub last_top_visible_group: Option<String>,
    #[frb(type_64bit_int)]
    pub history_max_items: Option<isize>,
    #[frb(type_64bit_int)]
    pub history_max_size: Option<isize>,
    pub settings_changed: Option<NaiveDateTime>,
    pub custom_data: HashSet<String>,
}

impl From<&keepass::db::Meta> for Meta {
    fn from(value: &keepass::db::Meta) -> Self {
        Self {
            generator: value.generator.clone(),
            database_name: value.database_name.clone(),
            database_name_changed: value.database_name_changed,
            database_description: value.database_description.clone(),
            database_description_changed: value.database_description_changed,
            default_username: value.default_username.clone(),
            default_username_changed: value.default_username_changed,
            maintenance_history_days: value.maintenance_history_days.map(|v| v as isize),
            color: value.color.clone(),
            master_key_changed: value.master_key_changed,
            master_key_change_rec: value.master_key_change_rec,
            master_key_change_force: value.master_key_change_force,
            memory_protection: value.memory_protection.clone(),
            recyclebin_enabled: value.recyclebin_enabled,
            recyclebin_uuid: value.recyclebin_uuid.map(|id| id.to_string()),
            recyclebin_changed: value.recyclebin_changed,
            entry_templates_group: value.entry_templates_group.map(|id| id.to_string()),
            entry_templates_group_changed: value.entry_templates_group_changed,
            last_selected_group: value.last_selected_group.map(|id| id.to_string()),
            last_top_visible_group: value.last_top_visible_group.map(|id| id.to_string()),
            history_max_items: value.history_max_items,
            history_max_size: value.history_max_size,
            settings_changed: value.settings_changed,
            custom_data: value.custom_data.keys().cloned().collect(),
        }
    }
}

#[frb(mirror(MemoryProtection))]
pub struct _MemoryProtection {
    pub protect_title: bool,
    pub protect_username: bool,
    pub protect_password: bool,
    pub protect_url: bool,
    pub protect_notes: bool,
}

#[frb(opaque)]
#[derive(Clone)]
pub struct Credentials {
    // 修复旧版依赖 kdbx.dart 中的一个错误
    // 对于密钥文件的解析中只要不是xml格式的都执行了 sha256 哈希
    // 这就导致旧版kdbx规范中的32位也进行了 sha256 哈希
    // 如果是 true 并且是32位的密钥文件, 使用 sha256 哈希
    try_legacy_keyfile: Option<bool>,
    key: DatabaseKey,
}

impl Credentials {
    #[frb(sync)]
    pub fn from(
        password: Option<String>,
        keyfile: Option<Vec<u8>>,
        try_legacy_keyfile: Option<bool>,
    ) -> Result<Self, KdbxError> {
        if password.is_none() && keyfile.is_none() {
            return Err(KdbxError::credentials_empty(
                "No password or keyfile was provided.",
            ));
        }

        let mut key = DatabaseKey::new();

        if let Some(pass) = password {
            key = key.with_password(pass.as_str());
        }

        if let Some(keyfile) = keyfile {
            let mut keyfile = keyfile.as_slice();
            key = key.with_keyfile(&mut keyfile)?;
        }

        Ok(Self {
            key,
            try_legacy_keyfile,
        })
    }

    #[allow(clippy::expect_used)]
    fn try_legacy_key(&self) -> DatabaseKey {
        let mut key = self.key.clone();
        if self.try_legacy_keyfile.unwrap_or(false)
            && let Some(keyfile) = self.key.get_keyfile()
            && keyfile.len() == 32
        {
            let keyfile = DatabaseKey::calculate_sha256(&[keyfile]);
            key = key
                .with_keyfile(&mut keyfile.as_slice())
                .expect("Slices don't read errors");
        }

        key
    }

    #[frb(sync)]
    pub fn form_composite_key(key: Vec<u8>) -> Result<Self, KdbxError> {
        Ok(Self {
            try_legacy_keyfile: None,
            key: DatabaseKey::form_composite_key(key)?,
        })
    }

    #[frb(sync)]
    pub fn get_composite_key(&self) -> Result<Vec<u8>, KdbxError> {
        Ok(self.key.get_composite_key()?.to_vec())
    }

    pub fn random_key_file() -> Result<Vec<u8>, KdbxError> {
        let keyfile = KeyFile::random()?;
        Ok(keyfile
            .to_xml()
            .map_err(|err| KdbxError::xml(err.to_string()))?
            .into_bytes())
    }
}

#[frb]
pub struct KdbxConfig {
    #[frb(non_final)]
    pub outer_cipher_config: OuterCipherConfig,
    #[frb(non_final)]
    pub compression_config: CompressionConfig,
    #[frb(non_final)]
    pub inner_cipher_config: InnerCipherConfig,
    #[frb(non_final)]
    pub kdf_config: KdfConfig,
}

impl From<KdbxConfig> for DatabaseConfig {
    fn from(val: KdbxConfig) -> Self {
        let mut db_config: DatabaseConfig = DatabaseConfig::default();

        db_config.outer_cipher_config = val.outer_cipher_config;
        db_config.compression_config = val.compression_config;
        db_config.inner_cipher_config = val.inner_cipher_config;
        db_config.kdf_config = val.kdf_config.into();
        db_config
    }
}

impl From<&DatabaseConfig> for KdbxConfig {
    fn from(value: &DatabaseConfig) -> Self {
        Self {
            outer_cipher_config: value.outer_cipher_config.clone(),
            compression_config: value.compression_config.clone(),
            inner_cipher_config: value.inner_cipher_config.clone(),
            kdf_config: KdfConfig::from(&value.kdf_config),
        }
    }
}

#[frb(mirror(OuterCipherConfig))]
pub enum _OuterCipherConfig {
    AES256,
    Twofish,
    ChaCha20,
}

#[frb(mirror(CompressionConfig))]
pub enum _CompressionConfig {
    None,
    GZip,
}

#[frb(mirror(InnerCipherConfig))]
pub enum _InnerCipherConfig {
    Plain,
    Salsa20,
    ChaCha20,
}

#[frb]
pub enum KdfConfig {
    Aes {
        #[frb(type_64bit_int)]
        rounds: u64,
    },
    Argon2 {
        #[frb(type_64bit_int)]
        iterations: u64,
        #[frb(type_64bit_int)]
        memory: u64,
        parallelism: u32,
        version: Argon2Version,
    },
    Argon2id {
        #[frb(type_64bit_int)]
        iterations: u64,
        #[frb(type_64bit_int)]
        memory: u64,
        parallelism: u32,
        version: Argon2Version,
    },
}

impl KdfConfig {
    #[frb(type_64bit_int)]
    pub fn benchmark(self, duration: Duration) -> u64 {
        let kdf = KdfConfig2::from(self);
        kdf.benchmark(duration)
    }
}

impl From<KdfConfig> for KdfConfig2 {
    fn from(val: KdfConfig) -> Self {
        match val {
            KdfConfig::Aes { rounds } => KdfConfig2::Aes { rounds },
            KdfConfig::Argon2 {
                iterations,
                memory,
                parallelism,
                version,
            } => KdfConfig2::Argon2 {
                iterations,
                memory,
                parallelism,
                version,
            },
            KdfConfig::Argon2id {
                iterations,
                memory,
                parallelism,
                version,
            } => KdfConfig2::Argon2id {
                iterations,
                memory,
                parallelism,
                version,
            },
        }
    }
}

impl From<&KdfConfig2> for KdfConfig {
    fn from(value: &KdfConfig2) -> Self {
        match *value {
            KdfConfig2::Aes { rounds } => KdfConfig::Aes { rounds },
            KdfConfig2::Argon2 {
                iterations,
                memory,
                parallelism,
                version,
            } => KdfConfig::Argon2 {
                iterations,
                memory,
                parallelism,
                version,
            },
            KdfConfig2::Argon2id {
                iterations,
                memory,
                parallelism,
                version,
            } => KdfConfig::Argon2id {
                iterations,
                memory,
                parallelism,
                version,
            },
            _ => panic!("non-exhaustive"),
        }
    }
}

#[frb(mirror(Argon2Version))]
pub enum _Argon2Version {
    Version10 = 0x10,
    Version13 = 0x13,
}

#[frb(mirror(Times))]
#[frb(serialize)]
pub struct _Times {
    pub creation: Option<NaiveDateTime>,
    pub last_modification: Option<NaiveDateTime>,
    pub last_access: Option<NaiveDateTime>,
    #[frb(non_final)]
    pub expiry: Option<NaiveDateTime>,
    pub location_changed: Option<NaiveDateTime>,
    #[frb(non_final)]
    pub expires: Option<bool>,
    #[frb(non_final)]
    pub usage_count: Option<usize>,
}

#[frb(mirror(AutoType))]
pub struct _AutoType {
    #[frb(non_final)]
    pub enabled: bool,
    #[frb(non_final)]
    pub default_sequence: Option<String>,
    #[frb(non_final)]
    pub data_transfer_obfuscation: DataTransferObfuscation,
    pub associations: Vec<AutoTypeAssociation>,
}

#[frb(mirror(DataTransferObfuscation))]
pub enum _DataTransferObfuscation {
    None,
    UseClipboard,
}

#[frb(mirror(AutoTypeAssociation))]
pub struct _AutoTypeAssociation {
    pub window: String,
    pub sequence: String,
}

#[frb(mirror(CustomDataItem))]
pub struct _CustomDataItem {
    pub value: Option<CustomDataValue>,
    pub last_modification_time: Option<NaiveDateTime>,
}

#[frb(mirror(CustomDataValue))]
pub enum _CustomDataValue {
    String(String),
    Binary(Vec<u8>),
}

#[derive(Clone)]
pub enum KdbxIcon {
    BuiltIn(i32),
    Custom(String, Option<Vec<u8>>),
}

impl From<&keepass::db::Icon> for KdbxIcon {
    fn from(value: &keepass::db::Icon) -> Self {
        match value {
            keepass::db::Icon::BuiltIn(id) => KdbxIcon::BuiltIn(*id as i32),
            keepass::db::Icon::Custom(id) => KdbxIcon::Custom(id.to_string(), None),
        }
    }
}

#[frb]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attachment {
    pub id: i32,
    pub name: String,
    pub size: i32,
    pub data: Option<Vec<u8>>,
    pub file_type: Option<FileType>,
}

impl Attachment {
    pub fn get_file_type(data: &[u8]) -> Option<FileType> {
        infer::get(data)
            .map(|ty| ty.into())
            .or_else(|| match content_inspector::inspect(data) {
                content_inspector::ContentType::UTF_8 => Some(FileType {
                    matcher: MatcherType::Text,
                    mime: "text/pain".into(),
                    ext: "txt".into(),
                }),
                _ => None,
            })
    }
}

#[frb(mirror(MatcherType))]
pub enum _MatcherType {
    App,
    Archive,
    Audio,
    Book,
    Doc,
    Font,
    Image,
    Text,
    Video,
    Custom,
}

#[frb]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileType {
    pub matcher: MatcherType,
    pub mime: String,
    pub ext: String,
}

impl From<infer::Type> for FileType {
    fn from(value: infer::Type) -> Self {
        FileType {
            matcher: value.matcher_type(),
            mime: value.mime_type().to_string(),
            ext: value.extension().to_string(),
        }
    }
}

#[frb(mirror(VariantDictionaryValue))]
pub enum _VariantDictionaryValue {
    UInt32(u32),
    UInt64(u64),
    Bool(bool),
    Int32(i32),
    Int64(i64),
    String(String),
    ByteArray(Vec<u8>),
}

#[derive(Debug, Clone)]
pub struct MergeLog {
    pub warnings: Vec<String>,
    pub events: Vec<MergeEvent>,
    pub dest_events: Vec<MergeEvent>,
}

impl From<MergeLog2> for MergeLog {
    fn from(value: MergeLog2) -> Self {
        Self {
            warnings: value.warnings,
            events: value
                .events
                .into_iter()
                .map(|item| MergeEvent {
                    target: item.target.into(),
                    event_type: item.event_type,
                })
                .collect(),
            dest_events: value
                .dest_events
                .into_iter()
                .map(|item| MergeEvent {
                    target: item.target.into(),
                    event_type: item.event_type,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct MergeEvent {
    pub target: MergeEventTarget,
    pub event_type: MergeEventType,
}

#[derive(Debug, Clone)]
pub enum MergeEventTarget {
    Entry(String),
    Group(String),
    Icon(String),
    Meta(MetaField),
    DeletedObject(String),
}

impl From<MergeEventTarget2> for MergeEventTarget {
    fn from(value: MergeEventTarget2) -> Self {
        match value {
            MergeEventTarget2::Entry(id) => MergeEventTarget::Entry(id.to_string()),
            MergeEventTarget2::Group(id) => MergeEventTarget::Group(id.to_string()),
            MergeEventTarget2::Icon(id) => MergeEventTarget::Icon(id.to_string()),
            MergeEventTarget2::Meta(field) => MergeEventTarget::Meta(field),
            MergeEventTarget2::DeletedObject(id) => MergeEventTarget::DeletedObject(id.to_string()),
        }
    }
}

#[frb(mirror(MergeEventType))]
pub enum _MergeEventType {
    Created,
    Deleted,
    LocationUpdated,
    Updated,
}

#[frb(mirror(MetaField))]
pub enum _MetaField {
    DatabaseName,
    DatabaseDescription,
    DefaultUsername,
    RecycleBin,
    EntryTemplatesGroup,
    MasterKeyChanged,
    MaintenanceHistoryDays,
    Color,
    MasterKeyChangeRec,
    MasterKeyChangeForce,
    MemoryProtection,
    HistoryMaxItems,
    HistoryMaxSize,
    Config,
    CustomData(String),
}

#[frb]
#[derive(Debug, Default, Clone)]
pub struct FieldSummary {
    pub urls: HashSet<String>,
    pub user_names: HashSet<String>,
    pub emails: HashSet<String>,
    pub tags: HashSet<String>,
    pub custom_fields: HashSet<String>,
    pub custom_icons: HashMap<String, Vec<u8>>,
    pub public_custom_data: HashSet<String>,
    pub total_entry_count: i32,
    pub total_group_count: i32,
}

impl FieldSummary {
    fn from(db: &Database) -> Self {
        let mut field_summary = Self {
            urls: HashSet::new(),
            user_names: HashSet::new(),
            emails: HashSet::new(),
            tags: HashSet::new(),
            custom_fields: HashSet::new(),
            custom_icons: HashMap::new(),
            public_custom_data: match &db.config.public_custom_data {
                Some(data) => data.keys().cloned().collect(),
                _ => HashSet::new(),
            },
            total_entry_count: db.num_entries() as i32,
            total_group_count: db.num_groups() as i32,
        };

        if let Some(recycle) = db.recycle_bin() {
            let mut recycled_groups = vec![recycle.id()];
            while let Some(group_id) = recycled_groups.pop() {
                let group = db.group(group_id).unwrap();
                field_summary.total_group_count -= 1;
                field_summary.total_entry_count -= group.entry_ids().count() as i32;
                recycled_groups.extend(group.group_ids());
            }
        }

        for entry in db.iter_all_entries() {
            field_summary.summary(&entry);
        }

        for icon in db.iter_all_custom_icons() {
            field_summary
                .custom_icons
                .insert(icon.id().to_string(), icon.data.clone());
        }

        field_summary
    }

    fn summary(&mut self, entry: &EntryRef<'_>) {
        for key in [KEY_URL, KEY_URL1, KEY_URL2, KEY_URL3, KEY_URL4, KEY_URL5] {
            if let Some(url) = entry.get(key)
                && !url.trim().is_empty()
            {
                self.urls.insert(url.into());
            }
        }

        if let Some(name) = entry.get(KEY_USER_NAME)
            && !name.trim().is_empty()
        {
            self.user_names.insert(name.into());
        }
        if let Some(email) = entry.get(KEY_EMAIL)
            && !email.trim().is_empty()
        {
            self.emails.insert(email.into());
        }

        self.tags.extend(entry.tags.clone());

        self.custom_fields.extend(
            entry
                .fields
                .keys()
                .filter(|&it| !KDBX_KEY_ALL.contains(&it.as_str()))
                .cloned(),
        );
    }
}

///
/// [["]字段名["]:]["]关键句["]
///
#[frb(ignore)]
#[derive(Debug)]
struct SearchInputParse {
    parse_objects: Vec<(Option<String>, String)>,
    ignore_case: bool,
}

impl SearchInputParse {
    fn from(value: String, ignore_case: bool) -> Self {
        let mut objects: Vec<(Option<String>, String)> = vec![];

        let mut chunk = String::new();
        let mut key: Option<String> = None;
        let mut quote: Option<char> = None;

        let mut commit = |key: Option<String>, value: String| {
            objects.push((
                key,
                if ignore_case {
                    value.to_lowercase()
                } else {
                    value
                },
            ));
        };

        let mut chars = value.chars().peekable();

        while let Some(c) = chars.next() {
            if let Some(q) = quote {
                if q == c {
                    // 引号闭合, key 存在, 或者下个值不是冒号
                    if !chunk.is_empty() && (key.is_some() || chars.peek() != Some(&':')) {
                        commit(key.take(), std::mem::take(&mut chunk));
                    }
                    quote = None;
                } else {
                    chunk.push(c);
                }
            } else if c.is_whitespace() {
                if !chunk.is_empty() {
                    commit(key.take(), std::mem::take(&mut chunk));
                    quote = None;
                }
            } else if c == ':' && key.is_none() && !chunk.is_empty() {
                key = Some(std::mem::take(&mut chunk));
            } else if c == '"' || c == '\'' {
                if !chunk.is_empty() {
                    commit(key.take(), std::mem::take(&mut chunk));
                }
                quote = Some(c);
            } else {
                chunk.push(c);
            }
        }

        if !chunk.is_empty() {
            commit(key, chunk);
        }

        Self {
            parse_objects: objects,
            ignore_case,
        }
    }

    pub fn is_match(&self, entry: &EntryRef<'_>) -> bool {
        for (key, value) in &self.parse_objects {
            if let Some(key) = key {
                let key = *MAP_FIELD_TABLE.get(key).unwrap_or(&key.as_str());

                if key == SPECIAL_KEY_TAGS {
                    for tag in &entry.tags {
                        if (self.ignore_case && tag.to_lowercase() == *value) || tag == value {
                            return true;
                        }
                    }
                } else if key == "Group" {
                    if (self.ignore_case && &entry.parent().name.to_lowercase() == value)
                        || &entry.parent().name == value
                    {
                        return true;
                    }
                } else if let Some(val) = entry.get(key)
                    && ((self.ignore_case && val.to_lowercase().contains(value))
                        || val.contains(value))
                {
                    return true;
                }
            } else {
                for tag in &entry.tags {
                    if (self.ignore_case && tag.to_lowercase() == *value) || tag == value {
                        return true;
                    }
                }
                for key in &KDBX_KEY_ALL[0..9] {
                    if let Some(val) = entry.get(key)
                        && ((self.ignore_case && val.to_lowercase().contains(value))
                            || val.contains(value))
                    {
                        return true;
                    }
                }
            }
        }
        false
    }
}

#[frb(dart_code = r#"
  factory AutofillMetadata.fromJson(Map<dynamic, dynamic> json) =>
      AutofillMetadata(
        fieldTypes: (json['fieldTypes'] as Iterable)
            .map((dynamic e) => e as String)
            .toSet(),
        manual: json["manual"] as bool?,
        packageName: json['packageName'] as String?,
        webDomain: json['webDomain'] as String?,
        webScheme: json['webScheme'] as String?,
      );
"#)]
#[derive(Clone)]
pub struct AutofillMetadata {
    pub manual: Option<bool>,
    pub package_name: Option<String>,
    pub web_domain: Option<String>,
    pub web_scheme: Option<String>,
    pub field_types: HashSet<String>,
}

#[frb(dart_code = r#"
  Map<String, Object?> toJson() => {
    'unlock': unlock,
    "manual": manual,
    'message': message,
    'data': data,
  };
"#)]
#[derive(Clone)]
pub struct AutofillDataset {
    #[frb(non_final)]
    pub unlock: Option<bool>,
    #[frb(non_final)]
    pub manual: Option<bool>,
    #[frb(non_final)]
    pub message: Option<String>,
    #[frb(non_final)]
    pub data: Option<Vec<HashMap<String, Option<String>>>>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct KdbxStatistics {
    // 附件
    pub attachments: Vec<(Attachment, Vec<(String, Option<u32>)>)>,
    // 自定义图标
    pub custom_icons: Vec<(String, Vec<(String, Option<u32>)>)>,
    // 过期
    pub expired_entries: Vec<String>,
    // 存在otp
    pub otp_entries: Vec<String>,
    // 重复密码
    pub reused_password_entries: Vec<Vec<String>>,
    // 短密码 小于8位
    pub short_password_entries: Vec<String>,
    // 弱密码
    pub weak_password_entries: Vec<String>,
}

impl KdbxStatistics {
    fn collect(db: &Database) -> Self {
        let mut attachments = Vec::new();
        let mut custom_icons = Vec::new();

        for item in db.iter_all_attachments() {
            let attachment = Attachment {
                id: item.id().id() as i32,
                name: String::new(),
                size: item.data.len() as i32,
                data: None,
                file_type: Attachment::get_file_type(item.data.get()),
            };

            let mut entries: HashMap<String, Option<u32>> = HashMap::new();

            for (id, hid) in item.get_entries() {
                entries
                    .entry(id.uuid().to_string())
                    .and_modify(|value| {
                        if value.is_some() && (hid.is_none() || *hid > *value) {
                            *value = *hid;
                        }
                    })
                    .or_insert(*hid);
            }

            attachments.push((attachment, entries.into_iter().collect::<Vec<_>>()));
        }

        for item in db.iter_all_custom_icons() {
            let mut entries: HashMap<String, Option<u32>> = HashMap::new();

            for (id, hid) in item.get_entries() {
                entries
                    .entry(id.uuid().to_string())
                    .and_modify(|value| {
                        if value.is_some() && (hid.is_none() || *hid > *value) {
                            *value = *hid;
                        }
                    })
                    .or_insert(*hid);
            }

            custom_icons.push((
                item.id().uuid().to_string(),
                entries
                    .into_iter()
                    .chain(
                        item.get_groups()
                            .iter()
                            .map(|id| (id.uuid().to_string(), None)),
                    )
                    .collect(),
            ));
        }

        let mut stack = vec![db.root().id()];
        let recycle_id = db.recycle_bin().map(|item| item.id());

        let mut expired_entries = Vec::new();
        let mut otp_entries = Vec::new();
        let mut short_password_entries = Vec::new();
        let mut weak_password_entries = Vec::new();
        let mut reused_password_entries: HashMap<String, Vec<String>> = HashMap::new();

        while let Some(id) = stack.pop() {
            if Some(id) == recycle_id {
                continue;
            }

            let group = db.group(id).unwrap();

            for item in group.entries() {
                let id = item.id().uuid().to_string();

                if item.times.is_expired() {
                    expired_entries.push(id.clone());
                }

                if item.get_otp().is_ok() {
                    otp_entries.push(id.clone());
                }

                if let Some(password) = item.get(KEY_PASSWORD).map(|item| item.to_string()) {
                    if password.len() < 8 {
                        short_password_entries.push(id.clone());
                    }
                    if PasswordCharacterSet::password_entropy(password.clone(), None) < 32.0 {
                        weak_password_entries.push(id.clone());
                    }
                    reused_password_entries
                        .entry(password)
                        .and_modify(|item| {
                            item.push(id.clone());
                        })
                        .or_insert(vec![id]);
                }
            }

            stack.extend(group.group_ids());
        }

        let (mut keys, values): (Vec<String>, Vec<Vec<String>>) =
            reused_password_entries.into_iter().unzip();

        keys.zeroize();

        let reused_password_entries: Vec<Vec<String>> =
            values.into_iter().filter(|item| item.len() > 1).collect();

        Self {
            attachments,
            custom_icons,
            expired_entries,
            otp_entries,
            reused_password_entries,
            short_password_entries,
            weak_password_entries,
        }
    }
}

impl PasswordCharacterSet {
    fn probable_char_set_length(text: &str) -> i32 {
        let mut result = [0; 6];
        for item in text.chars() {
            if PASS_LOWER_CASE_LETTERS.contains(item) {
                result[0] = 26
            } else if PASS_UPPER_CASE_LETTERS.contains(item) {
                result[1] = 26
            } else if PASS_NUMBERS.contains(item) {
                result[2] = 10
            } else if PASS_SYMBOLS.contains(item) {
                result[3] = 24
            } else if PASS_BRACKETS.contains(item) {
                result[4] = 8
            } else {
                result[5] += 1
            }
        }
        result.iter().sum()
    }

    #[frb(sync)]
    pub fn password_entropy(mut password: String, char_set: Option<String>) -> f32 {
        if password.is_empty() {
            return 0.0;
        }

        let mut length = if let Some(char_set) = char_set {
            char_set.len() as f32
        } else {
            Self::probable_char_set_length(&password) as f32
        };

        if length == 0.0 {
            length = password.chars().collect::<HashSet<_>>().len() as f32;
        }

        let len = password.len() as f32;

        password.zeroize();

        (len * length.log2()).round()
    }

    #[frb(sync)]
    pub fn random_password(
        length: i32,
        char_set: Option<Vec<String>>,
        each_set_include_one: Option<bool>,
    ) -> String {
        use rand::prelude::*;

        let length = length as usize;

        if length == 0 {
            return String::new();
        }

        let groups = char_set
            .as_ref()
            .map(|item| item.iter().map(|item| item.as_str()).collect())
            .unwrap_or_else(|| {
                vec![
                    PASS_LOWER_CASE_LETTERS,
                    PASS_UPPER_CASE_LETTERS,
                    PASS_NUMBERS,
                    PASS_SYMBOLS,
                    PASS_BRACKETS,
                ]
            });

        let mut rng = rand::rng();

        let mut values = Vec::new();
        let mut chars = Vec::new();

        let each_set_include_one = each_set_include_one.unwrap_or(true);

        for item in groups {
            let mut g_chars: Vec<_> = item.chars().collect();
            if g_chars.is_empty() {
                continue;
            }
            g_chars.shuffle(&mut rng);

            if each_set_include_one {
                values.push(g_chars.choose(&mut rng).unwrap().clone());
            }
            chars.extend(g_chars);
        }

        if chars.is_empty() {
            return String::new();
        }

        chars.shuffle(&mut rng);

        if values.len() >= length {
            values.shuffle(&mut rng);
            values.truncate(length);
            return values.into_iter().collect();
        }

        let remaining = length - values.len();
        for _ in 0..remaining {
            values.push(chars.choose(&mut rng).unwrap().clone());
        }
        values.shuffle(&mut rng);

        values.into_iter().collect()
    }
}

#[frb(rust2dart(dart_type = "Color", dart_code = "Color({})"))]
pub fn encode_color_type(color: Color) -> u32 {
    ((0xFF << 24) | (color.r as u32) << 16) | ((color.g as u32) << 8) | (color.b as u32)
}

#[frb(dart2rust(dart_type = "Color", dart_code = "{}.toARGB32()"))]
pub fn decode_color_type(val: u32) -> Color {
    Color {
        r: (val >> 16 & 0xff) as u8,
        g: (val >> 8 & 0xff) as u8,
        b: (val & 0xff) as u8,
    }
}

#[frb(unignore)]
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum KdbxError {
    // 解析uuid 错误
    ParseUuid { message: String, backtrace: String },
    // entry or group 不存在
    NotFound { message: String, backtrace: String },
    // 密钥是空的
    CredentialsEmpty { message: String, backtrace: String },
    // Io 错误
    Io { message: String, backtrace: String },
    // 密钥不准确
    IncorrectCredentials { message: String, backtrace: String },
    // 解析xml 错误
    XML { message: String, backtrace: String },
    // 密钥文件错误
    InvalidKeyFile { message: String, backtrace: String },
    // 未知错误, 一般不会出现, 为了处理 #[non_exhaustive]
    Unknown { message: String, backtrace: String },
    // kdbx 数据库损坏
    UnexpectedEof { message: String, backtrace: String },
    // 可能不是kdbx数据库/数据库损坏
    InvalidKDBXIdentifier { message: String, backtrace: String },
    // 不支持的kdbx版本
    InvalidKDBXVersion { message: String, backtrace: String },
    // 解密相关
    Cryptography { message: String, backtrace: String },
    // 数据库解析失败
    DatabaseFormat { message: String, backtrace: String },
    // 生成随机数失败
    GenerateRandom { message: String, backtrace: String },
    // 出现重复uuid
    DuplicateUuid { message: String, backtrace: String },
    // 移动组失败
    MoveGroup { message: String, backtrace: String },
    // 合并失败
    Merge { message: String, backtrace: String },
    // 无法删除根目录
    CannotDeleteRoot { message: String, backtrace: String },
}

impl KdbxError {
    fn parse_uuid(err: UuidError) -> KdbxError {
        KdbxError::ParseUuid {
            message: err.to_string(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }

    fn not_found(message: impl Into<String>) -> KdbxError {
        KdbxError::NotFound {
            message: message.into(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }

    fn credentials_empty(message: impl Into<String>) -> KdbxError {
        KdbxError::CredentialsEmpty {
            message: message.into(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }

    fn io(err: std::io::Error) -> KdbxError {
        KdbxError::Io {
            message: err.to_string(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }

    fn xml(message: impl Into<String>) -> KdbxError {
        KdbxError::XML {
            message: message.into(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }

    fn merge(message: impl Into<String>) -> KdbxError {
        KdbxError::Merge {
            message: message.into(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }
}

impl From<UuidError> for KdbxError {
    fn from(err: UuidError) -> Self {
        KdbxError::parse_uuid(err)
    }
}

impl From<std::io::Error> for KdbxError {
    fn from(err: std::io::Error) -> Self {
        KdbxError::io(err)
    }
}

impl From<DatabaseKeyError> for KdbxError {
    fn from(err: DatabaseKeyError) -> Self {
        match err {
            DatabaseKeyError::EmptyKey => KdbxError::credentials_empty(err.to_string()),
            DatabaseKeyError::IncorrectKey => KdbxError::IncorrectCredentials {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
            DatabaseKeyError::Io(_) => KdbxError::Io {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
            DatabaseKeyError::Xml(_) => KdbxError::XML {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
            DatabaseKeyError::InvalidKeyFile => KdbxError::InvalidKeyFile {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
            _ => KdbxError::Unknown {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
        }
    }
}
impl From<DatabaseOpenError> for KdbxError {
    fn from(err: DatabaseOpenError) -> Self {
        match err {
            DatabaseOpenError::Io(_) => KdbxError::Io {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
            DatabaseOpenError::UnexpectedEof => KdbxError::UnexpectedEof {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
            DatabaseOpenError::VersionParse(database_version_parse_error) => {
                database_version_parse_error.into()
            }
            DatabaseOpenError::UnsupportedVersion => KdbxError::InvalidKDBXVersion {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
            DatabaseOpenError::Key(database_key_error) => database_key_error.into(),
            DatabaseOpenError::Cryptography(_) => KdbxError::Cryptography {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
            DatabaseOpenError::Format(database_format_error) => database_format_error.into(),
            _ => KdbxError::Unknown {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
        }
    }
}

impl From<DatabaseVersionParseError> for KdbxError {
    fn from(err: DatabaseVersionParseError) -> Self {
        match err {
            DatabaseVersionParseError::UnexpectedEof => KdbxError::UnexpectedEof {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
            DatabaseVersionParseError::InvalidKDBXIdentifier => KdbxError::InvalidKDBXIdentifier {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
            DatabaseVersionParseError::InvalidKDBXVersion { .. } => KdbxError::InvalidKDBXVersion {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
            _ => KdbxError::Unknown {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
        }
    }
}

impl From<DatabaseFormatError> for KdbxError {
    fn from(err: DatabaseFormatError) -> Self {
        KdbxError::DatabaseFormat {
            message: err.to_string(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }
}

impl From<DestinationGroupNotFoundError> for KdbxError {
    fn from(err: DestinationGroupNotFoundError) -> Self {
        KdbxError::NotFound {
            message: err.to_string(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }
}

impl From<CustomIconNotFoundError> for KdbxError {
    fn from(err: CustomIconNotFoundError) -> Self {
        KdbxError::NotFound {
            message: err.to_string(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }
}

impl From<DatabaseSaveError> for KdbxError {
    fn from(err: DatabaseSaveError) -> Self {
        match err {
            DatabaseSaveError::Io(error) => error.into(),
            DatabaseSaveError::Serialization(_) => KdbxError::XML {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
            DatabaseSaveError::Key(database_key_error) => database_key_error.into(),
            DatabaseSaveError::Cryptography(_) => KdbxError::Cryptography {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
            DatabaseSaveError::Random(error) => error.into(),
            DatabaseSaveError::UnsupportedVersion => KdbxError::InvalidKDBXVersion {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
            _ => KdbxError::Unknown {
                message: err.to_string(),
                backtrace: std::backtrace::Backtrace::capture().to_string(),
            },
        }
    }
}

impl From<RandomError> for KdbxError {
    fn from(err: RandomError) -> Self {
        KdbxError::GenerateRandom {
            message: err.to_string(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }
}

impl From<DuplicateEntryIdError> for KdbxError {
    fn from(err: DuplicateEntryIdError) -> Self {
        KdbxError::DuplicateUuid {
            message: err.to_string(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }
}

impl From<DuplicateGroupIdError> for KdbxError {
    fn from(err: DuplicateGroupIdError) -> Self {
        KdbxError::DuplicateUuid {
            message: err.to_string(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }
}

impl From<MoveGroupError> for KdbxError {
    fn from(err: MoveGroupError) -> Self {
        KdbxError::MoveGroup {
            message: err.to_string(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }
}

impl From<MergeError> for KdbxError {
    fn from(err: MergeError) -> Self {
        KdbxError::Merge {
            message: err.to_string(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }
}

impl From<CannotDeleteRootError> for KdbxError {
    fn from(err: CannotDeleteRootError) -> Self {
        KdbxError::CannotDeleteRoot {
            message: err.to_string(),
            backtrace: std::backtrace::Backtrace::capture().to_string(),
        }
    }
}

impl std::fmt::Display for KdbxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KdbxError::ParseUuid { message, .. } => write!(f, "ParseUuid: {}", message),
            KdbxError::NotFound { message, .. } => write!(f, "NotFound: {}", message),
            KdbxError::CredentialsEmpty { message, .. } => {
                write!(f, "CredentialsEmpty: {}", message)
            }
            KdbxError::Io { message, .. } => write!(f, "Io: {}", message),
            KdbxError::IncorrectCredentials { message, .. } => {
                write!(f, "IncorrectCredentials: {}", message)
            }
            KdbxError::XML { message, .. } => write!(f, "XML: {}", message),
            KdbxError::InvalidKeyFile { message, .. } => {
                write!(f, "InvalidKeyFile: {}", message)
            }
            KdbxError::Unknown { message, .. } => {
                write!(f, "CredentialsUnknown: {}", message)
            }
            KdbxError::UnexpectedEof { message, .. } => {
                write!(f, "UnexpectedEof: {}", message)
            }
            KdbxError::InvalidKDBXIdentifier { message, .. } => {
                write!(f, "InvalidKDBXIdentifier: {}", message)
            }
            KdbxError::InvalidKDBXVersion { message, .. } => {
                write!(f, "InvalidKDBXVersion: {}", message)
            }
            KdbxError::Cryptography { message, .. } => {
                write!(f, "Cryptography: {}", message)
            }
            KdbxError::DatabaseFormat { message, .. } => {
                write!(f, "DatabaseFormat: {}", message)
            }
            KdbxError::GenerateRandom { message, .. } => {
                write!(f, "GenerateRandom: {}", message)
            }
            KdbxError::DuplicateUuid { message, .. } => {
                write!(f, "DuplicateUuid: {}", message)
            }
            KdbxError::MoveGroup { message, .. } => {
                write!(f, "MoveGroup: {}", message)
            }
            KdbxError::Merge { message, .. } => {
                write!(f, "Merge: {}", message)
            }
            KdbxError::CannotDeleteRoot { message, .. } => {
                write!(f, "CannotDeleteRoot: {}", message)
            }
        }
    }
}

impl std::error::Error for KdbxError {}

#[cfg(test)]
mod test {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// 一个用完即删的临时数据库路径
    struct TempFile(String);

    impl TempFile {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);

            let mut path = std::env::temp_dir();
            path.push(format!(
                "kdbxdb_test_{tag}_{}_{}.kdbx",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));

            Self(path.to_string_lossy().into_owned())
        }

        fn path(&self) -> String {
            self.0.clone()
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn credentials(password: &str) -> Credentials {
        Credentials::from(Some(password.to_string()), None, None).unwrap()
    }

    /// 测试用配置, 使用最轻量的 KDF 以免拖慢测试
    fn test_config() -> KdbxConfig {
        KdbxConfig {
            outer_cipher_config: OuterCipherConfig::AES256,
            compression_config: CompressionConfig::None,
            inner_cipher_config: InnerCipherConfig::Salsa20,
            kdf_config: KdfConfig::Aes { rounds: 10 },
        }
    }

    fn new_kdbx(file: &TempFile) -> Kdbx {
        Kdbx::create(
            credentials("password"),
            Some(test_config()),
            Some(file.path()),
            None,
        )
    }

    fn new_entry(parent: &str, title: &str) -> EntryData {
        EntryData {
            id: EntryId::new().to_string(),
            parent: parent.to_string(),
            fields: vec![
                (
                    KEY_TITLE.to_string(),
                    FieldValue::new(title.to_string(), None),
                ),
                (
                    KEY_PASSWORD.to_string(),
                    FieldValue::new("s3cr3t".to_string(), Some(true)),
                ),
            ],
            autotype: None,
            tags: vec![],
            times: Times::new(),
            custom_data: HashMap::new(),
            icon: None,
            foreground_color: None,
            background_color: None,
            override_url: None,
            quality_check: true,
            previous_parent_group: None,
            attachments: vec![],
        }
    }

    fn new_group(id: &str, parent: Option<String>, name: &str) -> GroupData {
        GroupData {
            id: id.to_string(),
            parent,
            name: name.to_string(),
            notes: None,
            tags: vec![],
            icon: None,
            times: Times::new(),
            custom_data: HashMap::new(),
            is_expanded: true,
            default_autotype_sequence: None,
            enable_autotype: None,
            enable_searching: None,
            enable_display: None,
            last_top_visible_entry: None,
            previous_parent_group: None,
            is_recycle_bin: false,
        }
    }

    fn root_id(kdbx: &Kdbx) -> String {
        kdbx.get_groups()
            .unwrap()
            .into_iter()
            .find(|group| group.parent.is_none())
            .expect("database without root group")
            .id
    }

    fn field(entry: &EntryData, key: &str) -> String {
        entry
            .fields
            .iter()
            .find(|(k, _)| k == key)
            .unwrap()
            .1
            .clone()
            .get()
            .get()
            .to_string()
    }

    #[test]
    fn field_value_roundtrip() {
        let plain = FieldValue::new("hello".to_string(), None);
        assert!(plain.salt.is_none());
        assert_eq!(plain.value, b"hello");

        let value = plain.get();
        assert!(!value.is_protected());
        assert_eq!(value.get().as_str(), "hello");

        let protected = FieldValue::new("hello".to_string(), Some(true));
        assert!(protected.salt.is_some());
        assert_ne!(protected.value, b"hello");

        let value = protected.get();
        assert!(value.is_protected());
        assert_eq!(value.get().as_str(), "hello");
    }

    #[test]
    fn transform_xor_is_reversible() {
        let value = b"hello world".to_vec();
        let salt = random_bytes(value.len());
        assert_eq!(salt.len(), value.len());

        let masked = transform_xor(&value, &salt);
        assert_ne!(masked, value);
        assert_eq!(transform_xor(&masked, &salt), value);
    }

    #[test]
    fn color_codec_roundtrip() {
        assert_eq!(
            encode_color_type(Color {
                r: 0x12,
                g: 0x34,
                b: 0x56
            }),
            0xff123456
        );

        let color = decode_color_type(0x123456);
        assert_eq!((color.r, color.g, color.b), (0x12, 0x34, 0x56));
    }

    #[test]
    fn credentials_need_password_or_keyfile() {
        assert!(Credentials::from(None, None, None).is_err());
        assert!(Credentials::from(Some("password".to_string()), None, None).is_ok());
    }

    #[test]
    fn create_initializes_meta_and_recycle_bin() {
        let kdbx = Kdbx::create(credentials("password"), Some(test_config()), None, None);

        let meta = kdbx.get_meta().unwrap();
        assert_eq!(meta.generator.as_deref(), Some("frb_keepass"));
        assert_eq!(meta.recyclebin_enabled, Some(true));

        let recycle_id = meta.recyclebin_uuid.expect("recycle bin was not created");
        let groups = kdbx.get_groups().unwrap();
        assert!(
            groups
                .iter()
                .any(|group| group.id == recycle_id && group.name == "Recycle Bin")
        );

        assert!(
            kdbx.get_entries(None, None, None, None, None)
                .unwrap()
                .is_empty()
        );

        // 没有 filepath 时无法保存
        assert!(kdbx.save_file(None).is_err());
    }

    #[test]
    fn lookups_with_unknown_ids_fail() {
        let kdbx = Kdbx::create(credentials("password"), Some(test_config()), None, None);
        let unknown = Uuid::new_v4().to_string();

        assert!(kdbx.get_entry("not-a-uuid".to_string(), None).is_err());
        assert!(kdbx.get_entry(unknown.clone(), None).is_err());
        assert!(
            kdbx.get_entries(None, Some(unknown.clone()), None, None, None)
                .is_err()
        );
        assert!(kdbx.get_attachment(42).is_err());
        assert!(kdbx.get_custom_data("missing".to_string(), None).is_none());
        assert!(kdbx.get_public_custom_data("missing".to_string()).is_none());
    }

    #[test]
    fn save_and_open_roundtrip() {
        let file = TempFile::new("roundtrip");

        {
            let kdbx = new_kdbx(&file);
            let root = root_id(&kdbx);

            let mut update_meta: UpdateMeta = kdbx.get_meta().unwrap().into();

            update_meta.database_name = Some("MyDatabase".to_string());

            kdbx.action(KdbxAction::UpdateEntry(new_entry(&root, "Alice")))
                .unwrap();
            kdbx.action(KdbxAction::UpdateMeta(update_meta)).unwrap();
        }

        let opened = Kdbx::open(
            credentials("password"),
            file.path(),
            || Box::pin(async {}) as DartFnFuture<()>,
            None,
        )
        .unwrap();

        assert_eq!(
            opened.get_meta().unwrap().database_name.as_deref(),
            Some("MyDatabase")
        );
        assert!(matches!(
            opened.get_config().unwrap().kdf_config,
            KdfConfig::Aes { rounds: 10 }
        ));

        let entries = opened.get_entries(None, None, None, None, None).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(field(&entries[0], KEY_TITLE), "Alice");
        assert_eq!(field(&entries[0], KEY_PASSWORD), "s3cr3t");

        assert!(
            Kdbx::open(
                credentials("wrong"),
                file.path(),
                || Box::pin(async {}) as DartFnFuture<()>,
                None
            )
            .is_err()
        );
    }

    #[test]
    fn update_entry_creates_then_modifies() {
        let file = TempFile::new("update_entry");
        let kdbx = new_kdbx(&file);
        let root = root_id(&kdbx);

        let entry = new_entry(&root, "Alice");
        let id = entry.id.clone();
        kdbx.action(KdbxAction::UpdateEntry(entry)).unwrap();

        let mut entry = new_entry(&root, "Alice Renamed");
        entry.id = id.clone();
        entry.tags = vec!["work".to_string()];
        kdbx.action(KdbxAction::UpdateEntry(entry)).unwrap();

        let stored = kdbx.get_entry(id, None).unwrap();
        assert_eq!(field(&stored, KEY_TITLE), "Alice Renamed");
        assert_eq!(stored.tags, vec!["work".to_string()]);
        assert_eq!(stored.parent, root);
    }

    #[test]
    fn update_group_creates_and_scopes_entries() {
        let file = TempFile::new("update_group");
        let kdbx = new_kdbx(&file);
        let root = root_id(&kdbx);

        let group_id = Uuid::new_v4().to_string();
        kdbx.action(KdbxAction::UpdateGroup(new_group(
            &group_id,
            Some(root.clone()),
            "Work",
        )))
        .unwrap();

        let groups = kdbx.get_groups().unwrap();
        let created = groups
            .iter()
            .find(|group| group.id == group_id)
            .expect("group was not created");
        assert_eq!(created.name, "Work");
        assert_eq!(created.parent.as_deref(), Some(root.as_str()));

        kdbx.action(KdbxAction::UpdateEntry(new_entry(&group_id, "Alice")))
            .unwrap();
        kdbx.action(KdbxAction::UpdateEntry(new_entry(&root, "Bob")))
            .unwrap();

        // 指定分组时只返回该分组(及其子组)内的条目
        let scoped = kdbx
            .get_entries(None, Some(group_id.clone()), None, None, None)
            .unwrap();
        assert_eq!(scoped.len(), 1);
        assert_eq!(field(&scoped[0], KEY_TITLE), "Alice");

        // 从根开始则两个条目都能拿到
        assert_eq!(
            kdbx.get_entries(None, None, None, None, None)
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn search_matches_fields_and_case_option() {
        let file = TempFile::new("search");
        let kdbx = new_kdbx(&file);
        let root = root_id(&kdbx);

        kdbx.action(KdbxAction::UpdateEntry(new_entry(&root, "Alice")))
            .unwrap();
        kdbx.action(KdbxAction::UpdateEntry(new_entry(&root, "Bob")))
            .unwrap();

        let search = |input: &str, case_sensitive: Option<bool>| {
            kdbx.get_entries(Some(input.to_string()), None, None, None, case_sensitive)
                .unwrap()
        };

        // 默认忽略大小写
        assert_eq!(search("alice", None).len(), 1);
        assert_eq!(search("alice", Some(true)).len(), 0);
        assert_eq!(search("Alice", Some(true)).len(), 1);

        // 字段别名 t -> Title
        assert_eq!(search("t:bob", None).len(), 1);
        assert_eq!(search("t:nobody", None).len(), 0);
    }

    #[test]
    fn trash_restore_and_delete() {
        let file = TempFile::new("trash");
        let kdbx = new_kdbx(&file);
        let root = root_id(&kdbx);

        let entry = new_entry(&root, "Alice");
        let id = entry.id.clone();
        kdbx.action(KdbxAction::UpdateEntry(entry)).unwrap();

        kdbx.action(KdbxAction::Move2Trash(vec![id.clone()]))
            .unwrap();

        let recycle_id = kdbx.get_meta().unwrap().recyclebin_uuid.unwrap();
        assert_eq!(kdbx.get_entry(id.clone(), None).unwrap().parent, recycle_id);
        // 回收站内的条目不会出现在普通列表中
        assert!(
            kdbx.get_entries(None, None, None, None, None)
                .unwrap()
                .is_empty()
        );

        kdbx.action(KdbxAction::Restore(vec![id.clone()])).unwrap();
        assert_eq!(kdbx.get_entry(id.clone(), None).unwrap().parent, root);
        assert_eq!(
            kdbx.get_entries(None, None, None, None, None)
                .unwrap()
                .len(),
            1
        );

        kdbx.action(KdbxAction::Delete(vec![id.clone()])).unwrap();
        assert!(kdbx.get_entry(id, None).is_err());
    }

    #[test]
    fn attachments_are_stored_and_readable() {
        let file = TempFile::new("attachment");
        let kdbx = new_kdbx(&file);
        let root = root_id(&kdbx);

        let mut entry = new_entry(&root, "Alice");
        entry.attachments = vec![Attachment {
            id: 0,
            name: "note.txt".to_string(),
            size: 3,
            data: Some(vec![1, 2, 3]),
            file_type: None,
        }];
        let id = entry.id.clone();
        kdbx.action(KdbxAction::UpdateEntry(entry)).unwrap();

        let stored = kdbx.get_entry(id, None).unwrap();
        assert_eq!(stored.attachments.len(), 1);

        let attachment = &stored.attachments[0];
        assert_eq!(attachment.name, "note.txt");
        assert_eq!(attachment.size, 3);
        // 列表里不带数据, 需要单独取
        assert!(attachment.data.is_none());
        assert_eq!(kdbx.get_attachment(attachment.id).unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn summary_collects_entry_fields() {
        let file = TempFile::new("summary");
        let kdbx = new_kdbx(&file);
        let root = root_id(&kdbx);

        let mut entry = new_entry(&root, "Alice");
        entry.fields.push((
            KEY_URL.to_string(),
            FieldValue::new("https://example.com".to_string(), None),
        ));
        entry.fields.push((
            KEY_USER_NAME.to_string(),
            FieldValue::new("alice".to_string(), None),
        ));
        entry.fields.push((
            KEY_EMAIL.to_string(),
            FieldValue::new("alice@example.com".to_string(), None),
        ));
        entry.fields.push((
            "MyField".to_string(),
            FieldValue::new("whatever".to_string(), None),
        ));
        entry.tags = vec!["work".to_string()];

        kdbx.action(KdbxAction::UpdateEntry(entry)).unwrap();

        let (summary, _, _) = kdbx.summary().unwrap();
        assert!(summary.urls.contains("https://example.com"));
        assert!(summary.user_names.contains("alice"));
        assert!(summary.emails.contains("alice@example.com"));
        assert!(summary.tags.contains("work"));
        assert!(summary.custom_fields.contains("MyField"));
        // 内置字段不算自定义字段
        assert!(!summary.custom_fields.contains(KEY_TITLE));
    }

    #[test]
    fn summary_does_not_count_groups_or_entries_under_the_recycle_bin() {
        let mut db = Database::new();
        Kdbx::enable_recyclebin(&mut db);
        db.root_mut().add_entry();
        db.root_mut().add_group().add_entry();
        let mut recycle = db.recycle_bin_mut().unwrap();
        recycle.add_entry();
        recycle.add_group().add_entry();

        let summary = FieldSummary::from(&db);
        assert_eq!(summary.total_group_count, 2);
        assert_eq!(summary.total_entry_count, 2);
    }

    #[test]
    fn statistics_include_custom_icon_groups_and_prefer_current_or_latest_references() {
        let mut db = Database::new();
        let (group_id, icon_id) = {
            let mut root = db.root_mut();
            let mut group = root.add_group();
            (group.id(), group.set_icon_custom_new(vec![1]).id())
        };
        let (entry_id, attachment_id) = {
            let mut root = db.root_mut();
            let mut entry = root.add_entry();
            entry.set_icon_custom(icon_id).unwrap();
            let attachment_id = entry
                .add_attachment("fixture.txt", Value::unprotected(vec![1, 2, 3]))
                .id();
            entry.track_changes().set_unprotected(KEY_TITLE, "Updated");
            (entry.id(), attachment_id)
        };

        let current = KdbxStatistics::collect(&db);
        assert_eq!(current.attachments[0].0.id, attachment_id.id() as i32);
        assert_eq!(current.attachments[0].1, vec![(entry_id.to_string(), None)]);
        assert_eq!(current.custom_icons[0].0, icon_id.to_string());
        assert_eq!(
            current.custom_icons[0]
                .1
                .iter()
                .cloned()
                .collect::<HashSet<_>>(),
            HashSet::from([(group_id.to_string(), None), (entry_id.to_string(), None)])
        );

        {
            let mut entry = db.entry_mut(entry_id).unwrap();
            let mut changes = entry.track_changes();
            changes.set_icon_builtin(0);
            changes.as_mut().remove_attachment_by_name("fixture.txt");
        }
        let historical = KdbxStatistics::collect(&db);
        assert_eq!(
            historical.attachments[0].1,
            vec![(entry_id.to_string(), Some(1))]
        );
        assert_eq!(
            historical.custom_icons[0]
                .1
                .iter()
                .cloned()
                .collect::<HashSet<_>>(),
            HashSet::from([
                (group_id.to_string(), None),
                (entry_id.to_string(), Some(1))
            ])
        );
    }

    #[test]
    fn modify_password_changes_the_key() {
        let file = TempFile::new("modify_password");

        {
            let mut kdbx = new_kdbx(&file);
            let root = root_id(&kdbx);

            kdbx.action(KdbxAction::UpdateEntry(new_entry(&root, "Alice")))
                .unwrap();
            kdbx.modify_password(credentials("new-password")).unwrap();
        }

        assert!(
            Kdbx::open(
                credentials("password"),
                file.path(),
                || Box::pin(async {}) as DartFnFuture<()>,
                None
            )
            .is_err()
        );
    }

    #[test]
    fn entry_data_clone_assigns_a_new_id() {
        let source = new_entry(&Uuid::new_v4().to_string(), "Alice");
        let copy = source.clone();

        assert_ne!(copy.id, source.id);
        assert_eq!(copy.parent, source.parent);
        assert_eq!(field(&copy, KEY_TITLE), "Alice");
    }

    fn expected(pairs: Vec<(Option<&str>, &str)>) -> Vec<(Option<String>, String)> {
        pairs
            .into_iter()
            .map(|(k, v)| (k.map(String::from), String::from(v)))
            .collect()
    }

    #[test]
    fn test_parse_all_cases() {
        // ============================================================
        // 第一部分：ignore_case = false
        // ============================================================
        let ignore = false;

        // 1. 空输入
        let parsed = SearchInputParse::from(String::new(), ignore);
        assert_eq!(parsed.parse_objects, vec![]);

        // 2. 纯空白
        let parsed = SearchInputParse::from("   \t\n  ".to_string(), ignore);
        assert_eq!(parsed.parse_objects, vec![]);

        // 3. 简单无字段
        let parsed = SearchInputParse::from("hello".to_string(), ignore);
        assert_eq!(parsed.parse_objects, expected(vec![(None, "hello")]));

        // 4. 简单字段
        let parsed = SearchInputParse::from("field:value".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(Some("field"), "value")])
        );

        // 5. 多个字段
        let parsed = SearchInputParse::from("a:1 b:2 c:3".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(Some("a"), "1"), (Some("b"), "2"), (Some("c"), "3")])
        );

        // 6. 值含空格未引号 → 分裂
        let parsed = SearchInputParse::from("field:value with space".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![
                (Some("field"), "value"),
                (None, "with"),
                (None, "space")
            ])
        );

        // 7. 双引号值
        let parsed = SearchInputParse::from("field:\"value with spaces\"".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(Some("field"), "value with spaces")])
        );

        // 8. 单引号值
        let parsed = SearchInputParse::from("field:'single quoted'".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(Some("field"), "single quoted")])
        );

        // 9. 混合引号和普通（多个字段）
        let input = r#"a:"hello world" b:'foo bar' c:plain"#.to_string();
        let parsed = SearchInputParse::from(input, ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![
                (Some("a"), "hello world"),
                (Some("b"), "foo bar"),
                (Some("c"), "plain")
            ])
        );

        // 10. key 带引号，后跟冒号
        let parsed = SearchInputParse::from("\"key\":value".to_string(), ignore);
        assert_eq!(parsed.parse_objects, expected(vec![(Some("key"), "value")]));

        // 11. key 带引号，后跟冒号和空格
        let parsed = SearchInputParse::from("\"key\": \"value\"".to_string(), ignore);
        assert_eq!(parsed.parse_objects, expected(vec![(Some("key"), "value")]));

        // 12. key 带引号，后跟空格（无冒号）
        let parsed = SearchInputParse::from("\"key\" value".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(None, "key"), (None, "value")])
        );

        // 13. 多个 key 引号
        let parsed = SearchInputParse::from("\"a\":1 \"b\":2".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(Some("a"), "1"), (Some("b"), "2")])
        );

        // 14. 混合 key 引号和无引号字段
        let parsed = SearchInputParse::from("\"a\":1 b:2".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(Some("a"), "1"), (Some("b"), "2")])
        );

        // 15. key 引号，值含空格未引号（分裂）
        let parsed = SearchInputParse::from("\"key\":value with space".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![
                (Some("key"), "value"),
                (None, "with"),
                (None, "space")
            ])
        );

        // 16. key 引号，值带引号
        let parsed = SearchInputParse::from("\"key\":\"value\"".to_string(), ignore);
        assert_eq!(parsed.parse_objects, expected(vec![(Some("key"), "value")]));

        // 17. key 引号，值带引号且内部含冒号
        let parsed = SearchInputParse::from("\"key\":\"a:b\"".to_string(), ignore);
        assert_eq!(parsed.parse_objects, expected(vec![(Some("key"), "a:b")]));

        // 18. 无字段名的引号块
        let parsed = SearchInputParse::from("\"just a quote\"".to_string(), ignore);
        assert_eq!(parsed.parse_objects, expected(vec![(None, "just a quote")]));

        // 19. 多个引号块无字段
        let parsed = SearchInputParse::from("\"a\" \"b\" 'c'".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(None, "a"), (None, "b"), (None, "c")])
        );

        // 20. 混合字段、引号和普通词
        let parsed = SearchInputParse::from(r#"a:"first" b second 'third'"#.to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![
                (Some("a"), "first"),
                (None, "b"),
                (None, "second"),
                (None, "third")
            ])
        );

        // 21. 引号前有普通块（空格分隔）
        let parsed = SearchInputParse::from("hello \"world\"".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(None, "hello"), (None, "world")])
        );

        // 22. 引号前有字段块（冒号）
        let parsed = SearchInputParse::from("field:value 'extra'".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(Some("field"), "value"), (None, "extra")])
        );

        // 23. 空引号夹在中间
        let parsed = SearchInputParse::from("hello \"\" world".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(None, "hello"), (None, "world")])
        );

        // 24. 空引号单独
        let parsed = SearchInputParse::from("\"\"".to_string(), ignore);
        assert_eq!(parsed.parse_objects, vec![]);

        // 25. 字段名后空引号（丢弃）
        let parsed = SearchInputParse::from("field:\"\"".to_string(), ignore);
        assert_eq!(parsed.parse_objects, vec![]);

        // 26. 未闭合引号（有字段名）
        let parsed = SearchInputParse::from("field:\"unclosed".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(Some("field"), "unclosed")])
        );

        // 27. 未闭合引号（无字段名）
        let parsed = SearchInputParse::from("\"no end".to_string(), ignore);
        assert_eq!(parsed.parse_objects, expected(vec![(None, "no end")]));

        // 28. 相邻引号无空格
        let parsed = SearchInputParse::from("hello'world'".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(None, "hello"), (None, "world")])
        );

        // 29. 字段后紧接引号（无空格）
        let parsed = SearchInputParse::from("field:\"value\"".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(Some("field"), "value")])
        );

        // 30. 多个字段带引号
        let parsed = SearchInputParse::from(
            r#"user:"alice" role:'admin' status:active"#.to_string(),
            ignore,
        );
        assert_eq!(
            parsed.parse_objects,
            expected(vec![
                (Some("user"), "alice"),
                (Some("role"), "admin"),
                (Some("status"), "active")
            ])
        );

        // 31. 多个冒号（后面的当作普通字符）
        let parsed = SearchInputParse::from("a:b:c".to_string(), ignore);
        assert_eq!(parsed.parse_objects, expected(vec![(Some("a"), "b:c")]));

        // 32. 冒号前后有空格（不作为分隔符）
        let parsed = SearchInputParse::from("a :b".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(None, "a"), (None, ":b")])
        );

        // 33. 带有 Unicode 字符
        let parsed = SearchInputParse::from("名字:张三 \"你好世界\"".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(Some("名字"), "张三"), (None, "你好世界")])
        );

        // 34. 混合多个空格和引号
        let parsed = SearchInputParse::from("a:1  b:'2 3'  c:4".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(Some("a"), "1"), (Some("b"), "2 3"), (Some("c"), "4")])
        );

        // 35. 多个冒号连续
        let parsed = SearchInputParse::from("a:b:c:d".to_string(), ignore);
        assert_eq!(parsed.parse_objects, expected(vec![(Some("a"), "b:c:d")]));

        // ============================================================
        // 第二部分：ignore_case = true
        // ============================================================
        let ignore = true;

        // 36. 普通字段值大写
        let parsed = SearchInputParse::from("field:VALUE".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(Some("field"), "value")])
        );

        // 37. key 引号，值大写
        let parsed = SearchInputParse::from("\"KEY\":VALUE".to_string(), ignore);
        assert_eq!(parsed.parse_objects, expected(vec![(Some("KEY"), "value")]));

        // 38. 值带引号大写
        let parsed = SearchInputParse::from("field:\"VALUE WITH SPACES\"".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(Some("field"), "value with spaces")])
        );

        // 39. 混合大小写字段
        let parsed = SearchInputParse::from("A:1 B:'TWO' C:THREE".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![
                (Some("A"), "1"),
                (Some("B"), "two"),
                (Some("C"), "three")
            ])
        );

        // 40. 未闭合引号大写
        let parsed = SearchInputParse::from("field:\"UNCLOSED".to_string(), ignore);
        assert_eq!(
            parsed.parse_objects,
            expected(vec![(Some("field"), "unclosed")])
        );
    }

    #[test]
    fn test_random_password() {
        // length
        assert_eq!(
            PasswordCharacterSet::random_password(0, None, None)
                .chars()
                .count(),
            0
        );
        assert_eq!(
            PasswordCharacterSet::random_password(4, None, None)
                .chars()
                .count(),
            4
        );

        // include char
        let password = PasswordCharacterSet::random_password(20, None, None);
        assert!(
            password
                .chars()
                .any(|char| PASS_LOWER_CASE_LETTERS.contains(char))
        );
        assert!(
            password
                .chars()
                .any(|char| PASS_UPPER_CASE_LETTERS.contains(char))
        );
        assert!(password.chars().any(|char| PASS_NUMBERS.contains(char)));
        assert!(password.chars().any(|char| PASS_SYMBOLS.contains(char)));
        assert!(password.chars().any(|char| PASS_BRACKETS.contains(char)));

        // custom char
        let custom_text = "µ∫√ç¬˚∆πø";
        let password =
            PasswordCharacterSet::random_password(20, Some(vec![custom_text.to_string()]), None);
        assert!(password.chars().all(|char| custom_text.contains(char)));

        // include char from each set
        let password = PasswordCharacterSet::random_password(
            20,
            Some(vec![PASS_LOWER_CASE_LETTERS.to_string()]),
            None,
        );
        assert!(
            password
                .chars()
                .any(|char| PASS_LOWER_CASE_LETTERS.contains(char))
        );

        let password = PasswordCharacterSet::random_password(
            20,
            Some(vec![PASS_UPPER_CASE_LETTERS.to_string()]),
            None,
        );
        assert!(
            password
                .chars()
                .any(|char| PASS_UPPER_CASE_LETTERS.contains(char))
        );

        let password =
            PasswordCharacterSet::random_password(20, Some(vec![PASS_NUMBERS.to_string()]), None);
        assert!(password.chars().any(|char| PASS_NUMBERS.contains(char)));

        let password =
            PasswordCharacterSet::random_password(20, Some(vec![PASS_SYMBOLS.to_string()]), None);
        assert!(password.chars().any(|char| PASS_SYMBOLS.contains(char)));

        let password =
            PasswordCharacterSet::random_password(20, Some(vec![PASS_BRACKETS.to_string()]), None);
        assert!(password.chars().any(|char| PASS_BRACKETS.contains(char)));
    }
}
