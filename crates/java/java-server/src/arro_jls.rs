//! The arro-jls server: a pure-Rust Java language server started as a regular
//! child process over stdio, without a JVM.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use lsp_client::lsp_types::notification::{DidChangeConfiguration, Notification};
use lsp_client::lsp_types::{
    ClientCapabilities, ClientInfo, InitializeParams, InitializeResult, TraceValue, WorkspaceFolder,
};
use lsp_client::uri::file_uri;
use lsp_client::{
    Client, CodeLensCapability, CodeLensSetup, ResponseError, SemanticTokensCapability,
    SemanticTokensSetup,
};
use platform::CanonPath;
use serde_json::{Value, json};
use sidecar::{Plan, ServerSpec};

use crate::import::ImportState;
use crate::log;
use crate::{Autobuild, CodeVision, InlayHints, InlayParameterNames, Runtime};

/// The stderr of arro-jls, which the sidecar writes and the crash checks read.
const LOG_FILE: &str = "arro-jls-stderr.log";

/// Held while the server runs: one server per project and state folder.
const LOCK_FILE: &str = "arro-jls.lock";

/// Where arro-jls lives and how to run it on one project.
#[derive(Clone, Debug)]
pub struct ArroJlsConfig {
    /// The arro-jls executable.
    pub executable: PathBuf,
    pub project_root: PathBuf,
    pub state_dir: PathBuf,
    /// The JDK Arro uses for the project; passed as `ARRO_JLS_JDK_HOME`.
    pub java_home: PathBuf,
    /// Every known SDK, one per feature version; the default one wins.
    pub runtimes: Vec<Runtime>,
    pub maven_settings: Option<PathBuf>,
    pub gradle_user_home: Option<PathBuf>,
    pub offline: bool,
    pub environment: HashMap<String, String>,
}

/// arro-jls as a server of the sidecar.
pub struct ArroJls {
    config: ArroJlsConfig,
    root: CanonPath,
    runtimes: Mutex<Vec<Runtime>>,
    inlay: Mutex<InlayHints>,
    code_vision: Mutex<CodeVision>,
    autobuild: Autobuild,
    imports: ImportState,
    started: Mutex<Option<SystemTime>>,
    messages: Mutex<Option<log::ServerLog>>,
    jvm_output: Mutex<u64>,
    semantic_tokens: SemanticTokensSetup,
    code_lens: CodeLensSetup,
    inspection_prefs: Mutex<Vec<(String, String)>>,
    code_style: Option<crate::code_style::ProjectStyle>,
    _lock: fs::File,
}

impl ArroJls {
    pub fn new(config: ArroJlsConfig) -> io::Result<Self> {
        let root = CanonPath::new(&config.project_root)?;
        let code_style = crate::code_style::read_project_style(&config.project_root);
        fs::create_dir_all(&config.state_dir)?;
        let lock = fs::File::create(config.state_dir.join(LOCK_FILE))?;
        if lock.try_lock().is_err() {
            let message = "arro-jls already runs for this project in another window";
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, message));
        }
        Ok(Self {
            runtimes: Mutex::new(config.runtimes.clone()),
            inlay: Mutex::new(InlayHints::default()),
            code_vision: Mutex::new(CodeVision::default()),
            autobuild: Autobuild::default(),
            imports: ImportState::new(),
            started: Mutex::new(None),
            messages: Mutex::new(None),
            jvm_output: Mutex::new(0),
            semantic_tokens: SemanticTokensSetup::new(),
            code_lens: CodeLensSetup::new(),
            inspection_prefs: Mutex::new(Vec::new()),
            code_style,
            root,
            config,
            _lock: lock,
        })
    }

    pub fn semantic_tokens(&self) -> SemanticTokensSetup {
        self.semantic_tokens.clone()
    }

    pub fn code_lens(&self) -> CodeLensSetup {
        self.code_lens.clone()
    }

    pub fn java_home(&self) -> &Path {
        &self.config.java_home
    }

    pub fn set_runtimes(&self, runtimes: Vec<Runtime>) {
        *self
            .runtimes
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = runtimes;
    }

    pub fn set_inlay_hints(&self, parameters: InlayParameterNames, types: bool) -> bool {
        let mut inlay = self
            .inlay
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let wanted = InlayHints { parameters, types };
        let changed = *inlay != wanted;
        *inlay = wanted;
        changed
    }

    pub fn set_code_vision(&self, usages: bool, implementations: bool) -> bool {
        let mut code_vision = self
            .code_vision
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let wanted = CodeVision {
            usages,
            implementations,
        };
        let changed = *code_vision != wanted;
        *code_vision = wanted;
        changed
    }

    /// The compiler severities the window sends, published to arro-jls as plain
    /// settings (`inspections`).
    pub fn set_inspection_prefs(&self, prefs: Vec<(String, String)>) -> bool {
        let mut current = self
            .inspection_prefs
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if *current == prefs {
            return false;
        }
        *current = prefs;
        true
    }

    /// The settings in the shape arro-jls reads from `initializationOptions` and
    /// `workspace/didChangeConfiguration`.
    pub fn settings(&self) -> Value {
        let inlay = *self
            .inlay
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let code_vision = *self
            .code_vision
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let inspections: serde_json::Map<String, Value> = self
            .inspection_prefs
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .iter()
            .map(|(key, value)| (key.clone(), json!(value)))
            .collect();
        let mut settings = json!({
            "codeLens": code_vision.usages || code_vision.implementations,
            "inlayHints": inlay.parameters != InlayParameterNames::None || inlay.types,
            "unresolvedDiagnostics": true,
            "codeVision": {
                "usages": code_vision.usages,
                "implementations": code_vision.implementations,
            },
            "inlayHintsSettings": {
                "parameters": inlay.parameters.as_setting(),
                "types": inlay.types,
            },
            "inspections": Value::Object(inspections),
        });
        let mut format = json!({"enabled": true});
        if let Some(style) = &self.code_style {
            if let Some(value) = style.indent_size {
                format["indentSize"] = json!(value);
            }
            if let Some(value) = style.continuation_indent {
                format["continuationIndent"] = json!(value);
            }
            if let Some(value) = style.tab_size {
                format["tabSize"] = json!(value);
            }
            if let Some(value) = style.use_tabs {
                format["useTabs"] = json!(value);
                format["insertSpaces"] = json!(!value);
            }
            if let Some(value) = style.right_margin {
                format["rightMargin"] = json!(value);
            }
            let import_order = crate::code_style::import_order(style);
            if !import_order.is_empty() {
                settings["importOrder"] = json!(import_order);
            }
            if let Some(value) = style
                .names_count_to_use_import_on_demand
                .or(style.class_count_to_use_import_on_demand)
            {
                settings["importOnDemandThreshold"] = json!(value);
                settings["staticImportOnDemandThreshold"] = json!(value);
            }
            if !style.packages_to_use_import_on_demand.is_empty() {
                settings["packagesToUseImportOnDemand"] =
                    json!(style.packages_to_use_import_on_demand);
            }
            if !style.import_layout.is_empty() {
                let layout: Vec<Value> = style
                    .import_layout
                    .iter()
                    .map(|entry| match entry {
                        crate::code_style::ImportEntry::Package {
                            name,
                            static_import,
                        } => json!({"name": name, "static": static_import}),
                        crate::code_style::ImportEntry::EmptyLine => json!({"emptyLine": true}),
                    })
                    .collect();
                settings["importLayout"] = json!(layout);
            }
        }
        settings["format"] = format;
        settings["java"] = json!({
            "autobuild": {"enabled": self.autobuild.enabled()},
            "completion": {
                "enabled": true,
                "postfix": {"enabled": true},
                "guessMethodArguments": "off",
                "filteredTypes": [
                    "java.awt.*",
                    "com.sun.*",
                    "sun.*",
                    "jdk.*",
                    "org.graalvm.*",
                    "io.micrometer.shaded.*",
                ],
            },
        });
        settings
    }

    pub fn autobuild(&self) -> Autobuild {
        self.autobuild.clone()
    }

    pub fn log_file(&self) -> PathBuf {
        self.config.state_dir.join(log::MESSAGES_LOG)
    }

    fn stderr_file(&self) -> PathBuf {
        self.config.state_dir.join(LOG_FILE)
    }

    pub fn append_jvm_output(&self) {
        let mut seen = self
            .jvm_output
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let path = self.stderr_file();
        let Some(metadata) = fs::metadata(&path).ok() else {
            return;
        };
        if metadata.len() < *seen {
            *seen = 0;
        }
        let Ok(mut file) = fs::File::open(&path) else {
            return;
        };
        if file.seek(SeekFrom::Start(*seen)).is_err() {
            return;
        }
        let mut bytes = Vec::new();
        if file.read_to_end(&mut bytes).is_err() {
            return;
        }
        let Some(end) = bytes
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map(|at| at + 1)
        else {
            return;
        };
        *seen += end as u64;
        let text = String::from_utf8_lossy(&bytes[..end]);
        let lines: String = text
            .lines()
            .filter(|line| !line.starts_with("WARNING:"))
            .map(|line| format!("{line}\n"))
            .collect();
        if lines.is_empty() {
            return;
        }
        let log = self
            .messages
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        if let Some(log) = log {
            log.section("--- server output ---", &lines);
            log.flush();
        }
    }

    pub fn flush_log(&self) {
        let log = self
            .messages
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        if let Some(log) = log {
            log.flush();
        }
    }

    pub fn watch_import_failure(
        &self,
    ) -> tokio::sync::watch::Receiver<Option<crate::ImportFailure>> {
        self.imports.watch_failure()
    }

    pub fn watch_importing(&self) -> tokio::sync::watch::Receiver<bool> {
        self.imports.watch_running()
    }

    pub fn watch_import_starts(&self) -> tokio::sync::watch::Receiver<u64> {
        self.imports.watch_starts()
    }

    fn log_message(&self, method: &str, params: &Value) {
        if !matches!(method, "window/logMessage" | "window/showMessage") {
            return;
        }
        let Some(text) = params.get("message").and_then(Value::as_str) else {
            return;
        };
        let level = match params.get("type").and_then(Value::as_i64) {
            Some(1) => "Error",
            Some(2) => "Warning",
            Some(3) => "Info",
            _ => "Log",
        };
        let log = self
            .messages
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        if let Some(log) = log {
            log.line(level, text);
        }
    }

    fn section(&self, section: &str) -> Value {
        let settings = self.settings();
        section
            .split('.')
            .filter(|part| !part.is_empty())
            .try_fold(&settings, |value, part| value.get(part))
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn environment(&self) -> HashMap<String, String> {
        let mut env = self.config.environment.clone();
        let runtimes = self
            .runtimes
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let java_home = runtimes
            .iter()
            .find(|runtime| runtime.default)
            .or_else(|| runtimes.first())
            .map(|runtime| runtime.home.clone())
            .unwrap_or_else(|| self.config.java_home.clone());
        if !java_home.as_os_str().is_empty() {
            env.insert(
                "ARRO_JLS_JDK_HOME".to_owned(),
                java_home.display().to_string(),
            );
        }
        if let Some(settings) = &self.config.maven_settings {
            env.insert(
                "ARRO_JLS_M2_SETTINGS".to_owned(),
                settings.display().to_string(),
            );
        }
        if let Some(home) = &self.config.gradle_user_home {
            env.insert("GRADLE_USER_HOME".to_owned(), home.display().to_string());
        }
        env
    }
}

impl ServerSpec for ArroJls {
    fn preflight(&self) -> Result<(), String> {
        if !self.config.executable.is_file() {
            return Err(format!(
                "arro-jls not found at {}",
                self.config.executable.display()
            ));
        }
        Ok(())
    }

    fn starting(&self) {
        self.imports.reset();
        let now = SystemTime::now();
        *self
            .started
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(now);
        *self
            .jvm_output
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = 0;
        let heading = format!("===== arro-jls started {} =====", log::timestamp(now));
        let opened = match log::ServerLog::open(&self.log_file(), &heading) {
            Ok(log) => Some(log),
            Err(error) => {
                eprintln!("the messages of the server are not saved: {error}");
                None
            }
        };
        let previous = {
            let mut messages = self
                .messages
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            std::mem::replace(&mut *messages, opened)
        };
        drop(previous);
    }

    fn crash_reason(&self) -> Option<String> {
        self.append_jvm_output();
        None
    }

    fn plan(&self) -> Plan {
        Plan {
            program: self.config.executable.clone(),
            args: Vec::new(),
            env: self.environment(),
            directory: Some(self.config.project_root.clone()),
            log: Some(self.stderr_file()),
            label: Some("Language server"),
        }
    }

    /// arro-jls indexes the project in its own background scan and queues requests
    /// until the index is ready, so the server is usable as soon as `initialize` ends.
    fn ready_on_initialize(&self) -> bool {
        true
    }

    fn initialize_params(&self) -> InitializeParams {
        let root = file_uri(&self.root);
        let name = self
            .config
            .project_root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let folders = root.as_ref().map(|uri| {
            vec![WorkspaceFolder {
                uri: uri.clone(),
                name,
            }]
        });
        InitializeParams {
            process_id: Some(std::process::id()),
            client_info: Some(ClientInfo {
                name: "Arro".to_owned(),
                version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            }),
            workspace_folders: folders,
            capabilities: capabilities(),
            trace: Some(TraceValue::Off),
            initialization_options: Some(self.settings()),
            ..Default::default()
        }
    }

    fn initialized(&self, client: &Client) {
        let _ = client.raw_notify(
            <DidChangeConfiguration as Notification>::METHOD,
            json!({"settings": self.settings()}),
        );
    }

    fn initialize_result(&self, result: &InitializeResult) {
        self.semantic_tokens
            .set(SemanticTokensCapability::from_server(&result.capabilities));
        self.code_lens
            .set(CodeLensCapability::from_server(&result.capabilities));
    }

    fn state_of(&self, method: &str, params: &Value) -> Option<sidecar::State> {
        self.log_message(method, params);
        self.imports.observe(method, params);
        None
    }

    fn request(&self, method: &str, params: Value) -> Result<Value, ResponseError> {
        match method {
            // The consumer of the sidecar redraws the labels and hints. A null answer
            // would stop the request here, so the method is passed on.
            "workspace/codeLens/refresh" | "workspace/inlayHint/refresh" => {
                Err(ResponseError::method_not_found(method))
            }
            "workspace/configuration" => {
                let items = params.get("items").and_then(Value::as_array);
                let values = items.into_iter().flatten().map(|item| {
                    self.section(
                        item.get("section")
                            .and_then(Value::as_str)
                            .unwrap_or_default(),
                    )
                });
                Ok(values.collect())
            }
            "workspace/applyEdit" => Ok(json!({"applied": false})),
            _ => Ok(Value::Null),
        }
    }
}

pub(crate) fn capabilities() -> ClientCapabilities {
    let capabilities = json!({
        "workspace": {
            "applyEdit": true,
            "workspaceEdit": {
                "documentChanges": true,
                "resourceOperations": ["create", "rename", "delete"],
            },
            "configuration": true,
            "didChangeConfiguration": {"dynamicRegistration": true},
            "didChangeWatchedFiles": {"dynamicRegistration": true},
            "symbol": {"dynamicRegistration": true},
            "executeCommand": {"dynamicRegistration": true},
            "workspaceFolders": true,
            // The server may ask for the labels again after a project-wide change.
            "codeLens": {"refreshSupport": true},
        },
        "textDocument": {
            "synchronization": {"didSave": true},
            "completion": {
                "completionItem": {
                    // Methods come back with `()` and a tab stop inside the brackets.
                    "snippetSupport": true,
                    "documentationFormat": ["markdown", "plaintext"],
                    "resolveSupport": {
                        "properties": ["documentation", "detail", "additionalTextEdits"],
                    },
                },
            },
            "hover": {"contentFormat": ["markdown", "plaintext"]},
            "signatureHelp": {
                "signatureInformation": {"documentationFormat": ["markdown", "plaintext"]},
            },
            "definition": {"linkSupport": false},
            "typeDefinition": {"linkSupport": false},
            "implementation": {"linkSupport": false},
            "references": {},
            "documentSymbol": {"hierarchicalDocumentSymbolSupport": true},
            "callHierarchy": {"dynamicRegistration": false},
            "typeHierarchy": {"dynamicRegistration": false},
            "formatting": {},
            "documentHighlight": {},
            // The server reports what a name is: a field, a parameter, a static member and
            // so on. The editor draws these over the syntax colours.
            "semanticTokens": {
                "dynamicRegistration": false,
                "requests": {"range": true, "full": true},
                "tokenTypes": [
                    "namespace", "type", "class", "enum", "interface", "struct",
                    "typeParameter", "parameter", "variable", "property", "enumMember",
                    "event", "function", "method", "macro", "keyword", "modifier",
                    "comment", "string", "number", "regexp", "operator", "decorator",
                ],
                "tokenModifiers": [
                    "declaration", "definition", "readonly", "static", "deprecated",
                    "abstract", "async", "modification", "documentation",
                    "defaultLibrary",
                ],
                "formats": ["relative"],
                "overlappingTokenSupport": false,
                "multilineTokenSupport": false,
                "augmentsSyntaxTokens": true,
            },
            "inlayHint": {"dynamicRegistration": false},
            "codeLens": {"dynamicRegistration": false},
            "rename": {"prepareSupport": true},
            "publishDiagnostics": {"relatedInformation": true},
            "codeAction": {
                "codeActionLiteralSupport": {
                    "codeActionKind": {
                        "valueSet": [
                            "", "quickfix", "refactor", "refactor.extract", "refactor.inline",
                            "refactor.rewrite", "source", "source.organizeImports",
                        ],
                    },
                },
                // The server may send an action without its edit and fill it in on
                // `codeAction/resolve`, when the row is shown.
                "resolveSupport": {"properties": ["edit"]},
                "dataSupport": true,
            },
        },
        "window": {"workDoneProgress": true},
    });
    serde_json::from_value(capabilities).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    fn config(name: &str) -> (ArroJlsConfig, PathBuf) {
        let root = test_support::scratch(name);
        let project = root.join("project");
        fs::create_dir_all(&project).unwrap();
        let executable = root.join(base::program::executable("arro-jls"));
        fs::write(&executable, b"").unwrap();
        let config = ArroJlsConfig {
            executable,
            project_root: project,
            state_dir: root.join("state"),
            java_home: root.join("jdk"),
            runtimes: Vec::new(),
            maven_settings: None,
            gradle_user_home: None,
            offline: true,
            environment: HashMap::new(),
        };
        (config, root)
    }

    #[test]
    fn plain_code_style_and_inspections_reach_the_settings() {
        let (config, root) = config("arro-jls-style");
        let style = config.project_root.join(".idea/codeStyles");
        fs::create_dir_all(&style).unwrap();
        fs::write(
            style.join("Project.xml"),
            r#"<code_scheme name="Project">
  <option name="RIGHT_MARGIN" value="100" />
  <JavaCodeStyleSettings>
    <option name="NAMES_COUNT_TO_USE_IMPORT_ON_DEMAND" value="3" />
    <option name="IMPORT_LAYOUT_TABLE">
      <value>
        <package name="" withSubpackages="true" static="false" />
        <emptyLine />
        <package name="java" withSubpackages="true" static="false" />
      </value>
    </option>
  </JavaCodeStyleSettings>
  <codeStyleSettings language="JAVA">
    <option name="INDENT_SIZE" value="2" />
    <option name="TAB_SIZE" value="2" />
    <option name="USE_TAB_CHARACTER" value="false" />
  </codeStyleSettings>
</code_scheme>"#,
        )
        .unwrap();
        fs::write(
            style.join("codeStyleConfig.xml"),
            r#"<component name="ProjectCodeStyleConfiguration"><state>
  <option name="USE_PER_PROJECT_SETTINGS" value="true" />
</state></component>"#,
        )
        .unwrap();
        let server = ArroJls::new(config).unwrap();
        let settings = server.settings();
        assert_eq!(settings["format"]["indentSize"], json!(2));
        assert_eq!(settings["format"]["tabSize"], json!(2));
        assert_eq!(settings["format"]["useTabs"], json!(false));
        assert_eq!(settings["format"]["rightMargin"], json!(100));
        assert_eq!(settings["importOrder"], json!(["java"]));
        assert_eq!(settings["importOnDemandThreshold"], json!(3));

        assert_eq!(server.settings()["inspections"], json!({}));
        let key = "org.eclipse.jdt.core.compiler.problem.unusedImport".to_owned();
        assert!(server.set_inspection_prefs(vec![(key.clone(), "warning".to_owned())]));
        assert_eq!(server.settings()["inspections"][&key], json!("warning"));
        assert!(!server.set_inspection_prefs(vec![(key.clone(), "warning".to_owned())]));
        assert!(server.set_inspection_prefs(vec![(key.clone(), "ignore".to_owned())]));
        assert_eq!(server.settings()["inspections"][&key], json!("ignore"));
        let _ = root;
    }

    #[test]
    fn completion_filtered_types_and_snippets_follow_vscode_java() {
        let (config, _) = config("arro-jls-completion");
        let server = ArroJls::new(config).unwrap();
        assert_eq!(
            server.settings()["java"]["completion"]["filteredTypes"],
            json!([
                "java.awt.*",
                "com.sun.*",
                "sun.*",
                "jdk.*",
                "org.graalvm.*",
                "io.micrometer.shaded.*"
            ])
        );
        let capabilities = serde_json::to_value(capabilities()).unwrap();
        assert_eq!(
            capabilities["textDocument"]["completion"]["completionItem"]["snippetSupport"],
            Value::Bool(true)
        );
        assert_eq!(
            server.settings()["java"]["completion"]["postfix"]["enabled"],
            Value::Bool(true)
        );
    }

    #[test]
    fn inlay_hints_and_code_vision_change_without_a_restart() {
        let (config, _) = config("arro-jls-inlay");
        let server = ArroJls::new(config).unwrap();
        assert_eq!(
            server.settings()["inlayHintsSettings"]["parameters"],
            json!("literals")
        );
        assert_eq!(
            server.settings()["inlayHintsSettings"]["types"],
            Value::Bool(false)
        );
        assert!(server.set_inlay_hints(InlayParameterNames::All, true));
        assert_eq!(
            server.settings()["inlayHintsSettings"]["parameters"],
            json!("all")
        );
        assert_eq!(
            server.settings()["inlayHintsSettings"]["types"],
            json!(true)
        );
        assert!(!server.set_inlay_hints(InlayParameterNames::All, true));

        assert_eq!(server.settings()["codeVision"]["usages"], json!(true));
        assert_eq!(
            server.settings()["codeVision"]["implementations"],
            json!(true)
        );
        assert!(server.set_code_vision(false, true));
        assert_eq!(server.settings()["codeVision"]["usages"], json!(false));
        assert!(!server.set_code_vision(false, true));
        assert!(server.set_code_vision(false, false));
        assert_eq!(
            server.settings()["codeVision"]["implementations"],
            json!(false)
        );
    }

    #[test]
    fn a_debug_session_turns_autobuild_off_until_the_last_one_ends() {
        let (config, _) = config("arro-jls-autobuild");
        let server = ArroJls::new(config).unwrap();
        assert_eq!(
            server.settings()["java"]["autobuild"]["enabled"],
            json!(true)
        );
        let first = server.autobuild();
        assert!(first.begin());
        assert_eq!(
            server.settings()["java"]["autobuild"]["enabled"],
            json!(false)
        );
        let second = server.autobuild();
        assert!(!second.begin());
        assert!(!second.end());
        assert_eq!(
            server.settings()["java"]["autobuild"]["enabled"],
            json!(false)
        );
        assert!(second.end());
        assert_eq!(
            server.settings()["java"]["autobuild"]["enabled"],
            json!(true)
        );
    }

    #[test]
    fn a_second_server_for_the_same_state_does_not_start() {
        let (config, _) = config("arro-jls-lock");
        let first = ArroJls::new(config.clone()).unwrap();
        let error = ArroJls::new(config).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        drop(first);
    }

    #[test]
    fn initialize_carries_settings_and_the_project_folder() {
        let (config, _) = config("arro-jls-initialize");
        let server = ArroJls::new(config).unwrap();
        let params = server.initialize_params();
        let options = params.initialization_options.unwrap();
        assert_eq!(options["unresolvedDiagnostics"], json!(true));
        assert_eq!(options["codeVision"]["usages"], json!(true));
        assert_eq!(
            options["java"]["completion"]["postfix"]["enabled"],
            json!(true)
        );
        let folders = params.workspace_folders.unwrap();
        assert_eq!(folders[0].name, "project");
        assert_eq!(params.client_info.unwrap().name, "Arro");
        assert!(
            params
                .capabilities
                .window
                .unwrap()
                .work_done_progress
                .unwrap()
        );
    }

    #[test]
    fn registrations_are_acknowledged_and_edits_are_refused() {
        let (config, _) = config("arro-jls-requests");
        let server = ArroJls::new(config).unwrap();
        assert_eq!(
            server
                .request("client/registerCapability", json!({}))
                .unwrap(),
            Value::Null
        );
        assert_eq!(
            server.request("workspace/applyEdit", json!({})).unwrap(),
            json!({"applied": false})
        );
    }
}
