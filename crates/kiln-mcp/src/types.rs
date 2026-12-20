use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolRisk {
    Read,
    Write,
    Dangerous,
}

#[derive(Clone, Debug)]
pub struct ToolDefinition {
    pub name: &'static str,
    pub description: &'static str,
    pub risk: ToolRisk,
    pub input_schema: Value,
}

#[derive(Clone, Debug)]
pub struct ApprovalPolicy {
    pub allow_writes: bool,
    pub allowed_dangerous: BTreeSet<String>,
}

impl ApprovalPolicy {
    /// Workspace writes are allowed; hardware and destructive operations are not.
    pub fn workspace_default() -> Self {
        Self {
            allow_writes: true,
            allowed_dangerous: BTreeSet::new(),
        }
    }

    pub fn with_allowed<I, S>(allowed: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            allow_writes: true,
            allowed_dangerous: allowed.into_iter().map(Into::into).collect(),
        }
    }

    pub fn authorize(&self, definition: &ToolDefinition) -> crate::Result<()> {
        match definition.risk {
            ToolRisk::Read => Ok(()),
            ToolRisk::Write if self.allow_writes => Ok(()),
            ToolRisk::Write => Err(crate::ToolError::ApprovalRequired(definition.name.into())),
            ToolRisk::Dangerous if self.allowed_dangerous.contains(definition.name) => Ok(()),
            ToolRisk::Dangerous => Err(crate::ToolError::ApprovalRequired(definition.name.into())),
        }
    }
}

impl Default for ApprovalPolicy {
    fn default() -> Self {
        Self::workspace_default()
    }
}

pub fn tool_definitions() -> Vec<ToolDefinition> {
    vec![
        definition("board_catalog","Search by board, chip or ID. Follow next_offset until null to see all boards.",ToolRisk::Read,schema(json!({"query":{"type":"string"},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":100}}),&[])),
 definition("board_options","List hardware configuration menus for an installed board or the selected FQBN.",ToolRisk::Read,schema(json!({"fqbn":{"type":"string"}}),&[])),
 definition("list_examples","Find installed Arduino examples by library or example name. Set example to Library/Name to read its main sketch.",ToolRisk::Read,schema(json!({"query":{"type":"string"},"example":{"type":"string"}}),&[])),
 definition("library_search","List installed Arduino libraries or search the package index by query.",ToolRisk::Read,schema(json!({"query":{"type":"string"}}),&[])),
 definition("install_package","Install an Arduino library or board core, including compiler tools. Requires approval.",ToolRisk::Dangerous,schema(json!({"kind":{"type":"string","enum":["library","core"]},"name":{"type":"string"}}),&["kind","name"])),
 definition("verify_matrix","Compile up to 12 FQBNs or PlatformIO environments sequentially without uploading.",ToolRisk::Write,schema(json!({"targets":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":12}}),&["targets"])),
 definition("test_project","Arduino compile check or PlatformIO test discovery, build or execution. Running PlatformIO tests can flash the chosen device. Requires approval.",ToolRisk::Dangerous,schema(json!({"action":{"type":"string","enum":["list","build","run"]},"environment":{"type":"string"},"filter":{"type":"string"},"port":{"type":"string"}}),&["action"])),
 definition("debug_avr","Debug last successful AVR ELF without hardware. Start resets, step executes one instruction, run resumes. Stop at byte PC, serial expectation, or cycle limit. Inspect registers, stack and digital pins.",ToolRisk::Write,schema(json!({"action":{"type":"string","enum":["start","inspect","step","run","stop"]},"cycles":{"type":"integer","minimum":1,"maximum":64000000},"break_pc":{"type":"integer"},"expect":{"type":"string"},"input":{"type":"string"},"analog0":{"type":"integer","minimum":0,"maximum":1023}}),&["action"])),
 definition(
            "overview",
            "Start here. Files, symbols, pins in use, pin conflicts, the selected board and port, and the last build, in one call.",
            ToolRisk::Read,
            schema(json!({}), &[]),
        ),
        definition(
            "outline",
            "List the functions, types, variables and macros in one file, or in the whole project.",
            ToolRisk::Read,
            schema(json!({"path": {"type": "string"}}), &[]),
        ),
        definition(
            "find_symbol",
            "Find where a function, type, variable or macro is defined and every place that uses it. More exact than search_code for names.",
            ToolRisk::Read,
            schema(json!({"name": {"type": "string"}}), &["name"]),
        ),
        definition(
            "check_pins",
            "Check every pin the code uses against the selected board: conflicts, missing pinMode, input-only, PWM, boot and flash pins. Use it after changing pins or boards.",
            ToolRisk::Read,
            schema(json!({}), &[]),
        ),
        definition(
            "memory_report",
            "List what uses the most flash and RAM in the last compiled firmware.",
            ToolRisk::Read,
            schema(
                json!({"limit": {"type": "integer", "minimum": 1, "maximum": 200}}),
                &[],
            ),
        ),
        definition(
            "explain_error",
            "Explain compiler, linker or upload messages: the likely cause, the fix and the library to install. compile already adds this to its diagnostics.",
            ToolRisk::Read,
            schema(json!({"text": {"type": "string"}}), &["text"]),
        ),
        definition(
            "decode_crash",
            "Decode an ESP32 or ESP8266 crash from serial output into a reason and the functions and lines behind it.",
            ToolRisk::Read,
            schema(json!({"text": {"type": "string"}}), &["text"]),
        ),
        definition(
            "doctor",
            "Check that the toolchain, board support, port and sketch are ready to build and upload. Use it when a build cannot start.",
            ToolRisk::Read,
            schema(json!({}), &[]),
        ),
        definition(
            "project_info",
            "Describe the open project and its selected target.",
            ToolRisk::Read,
            schema(json!({}), &[]),
        ),
        definition(
            "list_files",
            "List files in the workspace.",
            ToolRisk::Read,
            schema(json!({"prefix": {"type": "string"}}), &[]),
        ),
        definition(
            "read_file",
            "Read a UTF-8 file relative to the workspace.",
            ToolRisk::Read,
            schema(json!({"path": {"type": "string"}}), &["path"]),
        ),
        definition(
            "search_code",
            "Search text in workspace files.",
            ToolRisk::Read,
            schema(
                json!({"query": {"type": "string"}, "case_sensitive": {"type": "boolean"}, "max_results": {"type": "integer", "minimum": 1, "maximum": 500}}),
                &["query"],
            ),
        ),
        definition(
            "get_diagnostics",
            "Get diagnostics from the most recent build.",
            ToolRisk::Read,
            schema(json!({}), &[]),
        ),
        definition(
            "get_build_log",
            "Get the most recent build log.",
            ToolRisk::Read,
            schema(json!({}), &[]),
        ),
        definition(
            "get_size_report",
            "Get flash and RAM usage from the most recent build.",
            ToolRisk::Read,
            schema(json!({}), &[]),
        ),
        definition(
            "list_boards",
            "List targets reported by the active toolchain.",
            ToolRisk::Read,
            schema(json!({}), &[]),
        ),
        definition(
            "list_ports",
            "List currently detected serial ports.",
            ToolRisk::Read,
            schema(json!({}), &[]),
        ),
        definition(
            "serial_read",
            "Read bytes from an already open serial monitor.",
            ToolRisk::Read,
            schema(
                json!({"port": {"type": "string"}, "duration_ms": {"type": "integer", "minimum": 1, "maximum": 30000}, "max_bytes": {"type": "integer", "minimum": 1, "maximum": 1000000}}),
                &["port"],
            ),
        ),
        definition(
            "write_file",
            "Write a UTF-8 file inside the workspace.",
            ToolRisk::Write,
            schema(
                json!({"path": {"type": "string"}, "content": {"type": "string"}}),
                &["path", "content"],
            ),
        ),
        definition(
            "create_file",
            "Create a new file inside the workspace.",
            ToolRisk::Write,
            schema(
                json!({"path": {"type": "string"}, "content": {"type": "string"}}),
                &["path", "content"],
            ),
        ),
        definition(
            "edit_file",
            "Replace exact text in a workspace file.",
            ToolRisk::Write,
            schema(
                json!({"path": {"type": "string"}, "old_string": {"type": "string"}, "new_string": {"type": "string"}, "replace_all": {"type": "boolean"}}),
                &["path", "old_string", "new_string"],
            ),
        ),
        definition(
            "select_board",
            "Select the default FQBN or PlatformIO environment.",
            ToolRisk::Write,
            schema(
                json!({"fqbn": {"type": "string"}, "environment": {"type": "string"}}),
                &[],
            ),
        ),
        definition(
            "select_port",
            "Select the default serial port.",
            ToolRisk::Write,
            schema(json!({"port": {"type": "string"}}), &["port"]),
        ),
        definition(
            "compile",
            "Compile the open project with its selected toolchain.",
            ToolRisk::Write,
            schema(
                json!({"fqbn": {"type": "string"}, "environment": {"type": "string"}, "port": {"type": "string"}, "verbose": {"type": "boolean"}, "clean": {"type": "boolean"}}),
                &[],
            ),
        ),
        definition(
            "serial_open",
            "Open a serial monitor.",
            ToolRisk::Write,
            schema(
                json!({"port": {"type": "string"}, "baud": {"type": "integer", "minimum": 1}}),
                &["port"],
            ),
        ),
        definition(
            "serial_close",
            "Close a serial monitor.",
            ToolRisk::Write,
            schema(json!({"port": {"type": "string"}}), &["port"]),
        ),
        definition(
            "upload",
            "Flash compiled firmware; requires explicit approval.",
            ToolRisk::Dangerous,
            schema(
                json!({"fqbn": {"type": "string"}, "environment": {"type": "string"}, "port": {"type": "string"}, "verify": {"type": "boolean"}}),
                &[],
            ),
        ),
        definition(
            "serial_write",
            "Write bytes to a serial port; requires explicit approval.",
            ToolRisk::Dangerous,
            schema(
                json!({"port": {"type": "string"}, "content": {"type": "string"}, "line_ending": {"type": "string"}}),
                &["port", "content"],
            ),
        ),
        definition(
            "delete_file",
            "Delete a workspace file; requires explicit approval.",
            ToolRisk::Dangerous,
            schema(json!({"path": {"type": "string"}}), &["path"]),
        ),
    ]
}

fn definition(
    name: &'static str,
    description: &'static str,
    risk: ToolRisk,
    input_schema: Value,
) -> ToolDefinition {
    ToolDefinition {
        name,
        description,
        risk,
        input_schema,
    }
}

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    })
}
