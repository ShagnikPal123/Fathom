# fathom-core public contract (M1 to M4, from the Windows PC build)

This is the exact public surface of `fathom-core` as built and tested on Windows (function bodies, Display impls and tests omitted). Other crates (MCP server, voice, Mac backend, launch assets) should code against this. The full text lives in the same file in the main implementation branch once it is pushed. Status: M1-M3 tested on a Windows 11 PC; M4 (safety) in progress.

Note: `Platform` is NOT `Send + Sync` (the Windows implementation holds `Cell`/`RefCell`); build it on the thread that uses it.

```rust
// ===== platform.rs =====
pub enum PlatformError { Unavailable(String), Backend(String) }
pub trait Platform {
    fn observe(&self, req: &ObserveRequest) -> Result<Observation, PlatformError>;
    fn app_index(&self, _refresh: bool) -> Result<Vec<AppEntry>, PlatformError> { Ok(vec![]) } // default empty
    // observation_id 0 = "latest" for name/implicit targets; Target::Ref(n) needs the exact id
    fn act(&self, observation_id: u64, action: &Action, opts: &ActOptions) -> Result<ActResult, ActError>;
}

// ===== types.rs (all derive Debug, Clone, Serialize) =====
pub struct Bounds { pub x: i32, pub y: i32, pub width: u32, pub height: u32 }  // physical px
pub struct MonitorInfo { pub id: String /* "1","2" */, pub name: String /* \\.\DISPLAY1 */, pub bounds: Bounds,
                         pub work: Bounds, pub dpi_scale: f64, pub primary: bool, pub position: RelativePosition }
pub struct WindowInfo { pub id: u64 /* HWND */, pub title: String, pub process_name: String, pub pid: u32,
                        pub bounds: Bounds, pub monitor_id: Option<String>, pub focused: bool, pub elevated: bool }
pub enum Pattern { Invoke, Value, Toggle, ScrollItem, Scroll, SelectionItem, ExpandCollapse, RangeValue, Text }
pub struct UiNode { pub ref_id: u32 /* DFS from 1 */, pub role: String, pub name: String, pub value: Option<String>,
                    pub bounds: Bounds, pub enabled: bool, pub patterns: Vec<Pattern>, pub children: Vec<UiNode> }
pub struct UiTree { pub window_id: u64, pub window_title: String, pub root: UiNode, pub node_count: usize,
                    pub truncated: bool, pub note: Option<String> }
pub struct Timing { pub stage: String, pub millis: f64 }
pub struct Observation { pub id: u64, pub monitors: Vec<MonitorInfo>, pub windows: Vec<WindowInfo>,
                         pub ui_tree: Option<UiTree>, pub ui_error: Option<String>,
                         pub screenshot: Option<PathBuf>, pub timings: Vec<Timing> }
pub struct ObserveRequest { pub window_title: Option<String> /* None = foreground */, pub depth: usize /* 12 */,
                            pub max_nodes: usize /* 2000 */, pub time_budget_ms: u64 /* 3000 */,
                            pub include_tree: bool /* true */, pub screenshot: Option<PathBuf>, pub monitor: Option<String> } // Default

// ===== action.rs =====
#[serde(untagged)] pub enum Target { Ref(u32), Name(String) }   // Target::parse("12") = Ref, else Name
#[serde(rename_all = "lowercase")] pub enum Direction { Up, Down /* default */, Left, Right }
pub enum Side { Left, Right, Full /* default */ }
pub enum WindowOp { Minimize, Maximize, Restore, Close }
pub enum MouseButton { Left /* default */, Right, Middle }
#[serde(untagged)] pub enum Place { Point { x: i32, y: i32 }, Element(Target) }
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {   // derive Debug, Clone, PartialEq, Serialize, Deserialize
    Invoke { target: Target }, SetValue { target: Target, value: String }, Toggle { target: Target },
    Select { target: Target }, Expand { target: Target }, Collapse { target: Target },
    ScrollIntoView { target: Target },
    Scroll { target: Option<Target>, direction: Direction, pages: f64 /* default 1.0 */ },
    FocusWindow { title: String }, LaunchApp { name: String, wait_ms: Option<u64> },
    Type { text: String, target: Option<Target> }, Key { chord: String, window: Option<String> },
    Click { target: Option<Target>, x: Option<i32>, y: Option<i32>, button: MouseButton, count: u32 /* default 1 */ },
    Drag { from: Place, to: Place, button: MouseButton }, Hold { key: String }, Release { key: String },
    Paste { text: String, target: Option<Target> },
    WindowMove { title: String, monitor: String, side: Side }, WindowOp { title: String, op: WindowOp },
    ReleaseAll,
}
impl Action { pub fn uses_elements(&self) -> bool; pub fn verb(&self) -> &'static str }
pub enum Method { Uia, WindowMsg, WindowMgmt, SimulatedInput }   // tried in this order
pub struct ActResult { pub method: Method, pub verified: bool /* post-condition observed */, pub note: String, pub millis: f64 }
pub enum ActError {
    Stale { given: u64, current: u64 }, NotFound(String), Elevated(String),
    ApprovalRequired { label: String, word: String }, Unsupported(String), UserActive(String), Aborted(String),
    OutOfScope(String) /* new M4 */, Blocked(String) /* new M4: declined or nobody to ask */, Backend(String),
}  // kind() -> &'static str, Display, Error
pub struct ActOptions { pub approved: bool /* set only by the platform after an on-screen prompt; no CLI flag */,
                        pub idle_ms: u64 /* 1500 */, pub idle_wait_ms: u64 /* 10000 */, pub force_simulated: bool,
                        pub skip_uia: bool, pub pointer_ms: u64 }   // Default

// ===== model.rs =====
pub enum Effort { Instant, Normal /* default */, Deep }   // parse(), name(), max_steps() 1/12/30, max_nodes() 120/250/600,
                                                            // max_depth() 8/10/14, thinking() (Deep), verifies() (!Instant)
pub struct Outline { pub full: String, pub diff: Option<String>, pub nodes: usize, pub digest: u64 }
pub struct HistoryItem { pub step: u32, pub action: Action, pub outcome: String, pub changed: Option<bool>, pub verified: bool }
pub struct StepRequest<'a> { pub task: &'a str, pub effort: Effort, pub step: u32, pub steps_this_run: u32,
                             pub outline: &'a Outline, pub history: &'a [HistoryItem], pub observation_id: u64 }  // Copy
pub enum Decision { Act(Action), Done(String), Fail(String) }
pub struct Usage { pub input_tokens: u32, pub output_tokens: u32, pub cached_tokens: u32 }
pub struct StepReply { pub decision: Decision, pub usage: Usage, pub millis: f64, pub raw: String }
pub enum ModelError { NotReady(String), Transport(String), BadReply(String), Auth(String) }
pub enum ModelState { Loading, Ready, Failed(String) }
pub trait Model: Send + Sync {
    fn name(&self) -> String;
    fn state(&self) -> ModelState { ModelState::Ready }
    fn warm_up(&self) {}
    fn step(&self, req: &StepRequest<'_>) -> Result<StepReply, ModelError>;
    fn pick_app(&self, _query: &str, _candidates: &[String]) -> Result<Option<usize>, ModelError> { Ok(None) }
    fn reset(&self) {}
}
// No ModelRouter yet (design: docs/ROUTER-DESIGN.md).
// Loop entry: run_agent(platform: &dyn Platform, model: &dyn Model, TaskState, &AgentConfig, &Cancel, on_state, on_step) -> Report

// ===== safety.rs (new in M4; process-wide statics) =====
request_kill() / clear_kill() / is_killed()   // checked by Cancel::is_cancelled, input sessions, platform act()
pub struct Scope { pub app: Option<String>, pub display: Option<String> }
set_scope(Scope) / scope() / check_scope(process, title, monitor) -> Result<(), String>
pub trait Approver: Send + Sync { fn approve(&self, what: &str) -> bool }
set_approver(Box<dyn Approver>) / has_approver() / ask_approval(&str) -> Option<bool>   // None = nobody can be asked, action refused
// action log: action_log(source: &str, serde_json::Value) appends JSONL to <home>/log/actions-YYYY-MM-DD.jsonl;
// typed/pasted text is logged as "<N chars>" only.
```
