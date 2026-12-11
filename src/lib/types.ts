/**
 * TypeScript mirror of `src-tauri/src/model.rs`. Keep both in sync.
 * All sizes are bytes; all timestamps are Unix epoch milliseconds.
 */

export type Category =
  | "cache"
  | "buildArtifacts"
  | "developerTools"
  | "dockerStorage"
  | "applicationData"
  | "logs"
  | "downloads"
  | "userData"
  | "binaryData"
  | "systemFiles"
  | "unknown";

export type Confidence = "high" | "medium" | "low";

export interface Classification {
  category: Category;
  label: string;
  explanation: string;
  ruleId: string;
  confidence: Confidence;
  matchedPath: string | null;
}

export interface DiskInfo {
  mountPoint: string;
  fileSystem: string;
  totalBytes: number;
  availableBytes: number;
  usedBytes: number;
}

/** A drive the user can scan (`list_drives`). macOS lists only the home volume. */
export interface DriveInfo {
  /** Where it is mounted, such as `C:\` or `/`. */
  root: string;
  /** Volume label, such as "Data"; empty when it has none. */
  label: string;
  fileSystem: string;
  totalBytes: number;
  availableBytes: number;
  usedBytes: number;
  kind: "fixed" | "removable";
}

export interface AppEnvironment {
  homeDir: string;
  os: string;
  arch: string;
  appVersion: string;
  readOnly: boolean;
  /** Why an update cannot install where the app is (e.g. run from the disk image). */
  updateBlocked: string | null;
  /** Installed from the Microsoft Store, which updates it. */
  storeManaged: boolean;
}

export interface ScanProgress {
  scanId: string;
  filesScanned: number;
  dirsScanned: number;
  bytesScanned: number;
  currentPath: string;
  elapsedMs: number;
  /** App containers set aside to measure last; 0 when there are none. */
  containersTotal: number;
  containersDone: number;
}

export type ScanStatus = "completed" | "cancelled" | "failed";

export interface ScanFinished {
  scanId: string;
  status: ScanStatus;
  error: string | null;
}

export interface CategoryTotal {
  category: Category;
  bytes: number;
  fileCount: number;
}

export interface FileEntry {
  path: string;
  name: string;
  bytes: number;
  logicalBytes: number;
  modifiedMs: number | null;
  classification: Classification;
}

export interface DetectedLocation {
  path: string;
  bytes: number;
  fileCount: number;
  /** Broad area that can contain other detected locations. */
  container: boolean;
  classification: Classification;
}

export interface DirectorySize {
  path: string;
  bytes: number;
  fileCount: number;
  classification: Classification;
}

export interface ScanIssue {
  path: string;
  message: string;
}

export interface ScanSummary {
  id: string;
  root: string;
  startedAtMs: number;
  finishedAtMs: number;
  durationMs: number;
  totalBytes: number;
  fileCount: number;
  dirCount: number;
  symlinkCount: number;
  skippedVolumes: number;
  errorCount: number;
  errorSamples: ScanIssue[];
  categories: CategoryTotal[];
  largestFiles: FileEntry[];
  detectedLocations: DetectedLocation[];
  heavyDirectories: DirectorySize[];
  /**
   * Personal files by type, largest types first, without the files
   * themselves (`api.getFileKindFiles`). Empty before 0.6 scans.
   */
  fileKinds?: FileKindTotals[];
}

export type FileKind = "videos" | "images" | "audio" | "archives" | "installers" | "documents";

export interface FileKindTotals {
  kind: FileKind;
  bytes: number;
  fileCount: number;
  /** How many files the scan listed (largest first, at most 2,000, each at least 25 KB). */
  listed: number;
}

export type EntryKind = "directory" | "file" | "symlink" | "other";

export interface DirectoryEntry {
  name: string;
  path: string;
  kind: EntryKind;
  bytes: number | null;
  fileCount: number | null;
  modifiedMs: number | null;
  extension: string | null;
  classification: Classification;
}

export interface DirectoryListing {
  path: string;
  parent: string | null;
  scanRoot: string;
  bytes: number | null;
  entries: DirectoryEntry[];
  omittedCount: number;
  omittedBytes: number;
  classification: Classification;
}

export interface ItemDetails {
  path: string;
  name: string;
  kind: EntryKind;
  bytes: number | null;
  logicalBytes: number | null;
  fileCount: number | null;
  createdMs: number | null;
  modifiedMs: number | null;
  accessedMs: number | null;
  readonly: boolean;
  symlinkTarget: string | null;
  classification: Classification;
}

export interface ScanRecord {
  id: string;
  root: string;
  startedAtMs: number;
  finishedAtMs: number;
  durationMs: number;
  totalBytes: number;
  fileCount: number;
  dirCount: number;
  errorCount: number;
  status: ScanStatus;
}

/** Error shape returned by every Rust command. */
export interface AppError {
  kind: string;
  message: string;
}

// ---- Recommendations & cleanup (src-tauri/src/model.rs) -------------------

export type Tier = "likelySafe" | "reviewFirst" | "keep";
export type CleanupMethod = "trash" | "delete";

/** The scan saved between launches. */
export interface SavedScanInfo {
  /** Size of the saved results file; `null` when nothing is saved. */
  fileBytes: number | null;
}

export interface Recommendation {
  id: string;
  title: string;
  path: string;
  bytes: number;
  fileCount: number;
  tier: Tier;
  confidence: Confidence;
  classification: Classification;
  detectedBecause: string;
  safeBecause: string;
  risks: string;
  proposedAction: string;
  /** Empty: DiskPilot offers no automated action for this item. */
  methods: CleanupMethod[];
  /** A command the user can run themselves; DiskPilot never runs it. */
  alternative: string | null;
  estimatedReclaimBytes: number;
  lastActivityMs: number | null;
  notes: string[];
  /** "scan", or the id of the developer-tool analyzer that found it. */
  source: string;
  /** Older version, leftover, installer or duplicate, with the evidence. */
  marker?: Marker | null;
  /** The app to clear this in; DiskPilot only opens it. */
  clearInApp?: string | null;
}

export type MarkerKind = "olderVersion" | "leftover" | "installer" | "duplicate";

export interface Marker {
  kind: MarkerKind;
  /** The evidence, e.g. "DataGrip 2025.2 is newer". */
  detail: string;
}

export interface PlanItem {
  recommendationId: string;
  title: string;
  path: string;
  bytes: number;
  fileCount: number;
  tier: Tier;
  operation: string;
}

export interface PlanRejection {
  recommendationId: string;
  path: string;
  reason: string;
}

export interface CleanupPlan {
  id: string;
  createdAtMs: number;
  method: CleanupMethod;
  items: PlanItem[];
  rejected: PlanRejection[];
  totalBytes: number;
  warnings: string[];
}

export type ItemStatus = "succeeded" | "failed" | "skipped";
export type ActionStatus = "succeeded" | "partial" | "failed";

export interface CleanupItemResult {
  target: string;
  operation: string;
  bytes: number;
  status: ItemStatus;
  error: string | null;
}

export interface CleanupRecord {
  id: string;
  kind: "files" | "docker" | "trash" | "wsl";
  title: string;
  startedAtMs: number;
  finishedAtMs: number;
  status: ActionStatus;
  bytesFreed: number;
  bytesTrashed: number;
  items: CleanupItemResult[];
}

// ---- Trash (src-tauri/src/trash.rs) ---------------------------------------

export type TrashAccess = "granted" | "denied";

export interface TrashSummary {
  access: TrashAccess;
  items: number;
  totalBytes: number;
  totalFiles: number;
}

export interface TrashEntry {
  name: string;
  bytes: number;
  files: number;
  isDir: boolean;
}

export interface TrashPreview {
  id: string;
  createdAtMs: number;
  access: TrashAccess;
  /** Largest first. */
  entries: TrashEntry[];
  totalBytes: number;
  totalFiles: number;
}

/** How far a running cleanup has got (cleanup://progress). */
export interface CleanupProgress {
  planId: string;
  itemsDone: number;
  itemsTotal: number;
  bytesDone: number;
  /** The last item handled, by name. */
  current: string | null;
}

export interface TrashProgress {
  previewId: string;
  entriesDone: number;
  entriesTotal: number;
  bytesRemoved: number;
  filesRemoved: number;
  current: string | null;
  /** Indexes of finished entries that were not fully removed. */
  notRemoved: number[];
}

/** How far listing the Trash has got, before the preview is ready. */
export interface TrashListing {
  previewId: string;
  /** Top-level items measured completely. */
  entriesDone: number;
  entriesTotal: number;
  /** Size and files counted so far, including the item being measured. */
  bytes: number;
  files: number;
  current: string | null;
}

export interface TrashResult {
  record: CleanupRecord;
  filesRemoved: number;
  cancelled: boolean;
  permissionDenied: boolean;
}

// ---- Docker (src-tauri/src/docker) ----------------------------------------

export type DockerState = "notInstalled" | "notRunning" | "running";

export interface DockerStatus {
  state: DockerState;
  cliPath: string | null;
  clientVersion: string | null;
  serverVersion: string | null;
  platform: string | null;
  message: string | null;
}

export interface UsageRow {
  totalCount: number;
  active: number;
  sizeBytes: number;
  reclaimableBytes: number;
}

export interface DockerUsage {
  images: UsageRow;
  containers: UsageRow;
  volumes: UsageRow;
  buildCache: UsageRow;
}

export interface DockerImage {
  id: string;
  shortId: string;
  repository: string;
  tag: string;
  createdAtMs: number | null;
  sizeBytes: number;
  sharedBytes: number;
  uniqueBytes: number;
  usedBy: string[];
  dangling: boolean;
}

export interface DockerContainer {
  id: string;
  shortId: string;
  name: string;
  image: string;
  imageId: string | null;
  state: string;
  status: string;
  running: boolean;
  createdAtMs: number | null;
  sizeBytes: number;
  mounts: string[];
  composeProject: string | null;
}

export interface DockerVolume {
  name: string;
  driver: string;
  sizeBytes: number | null;
  links: number | null;
  usedBy: string[];
  composeProject: string | null;
}

export interface BuildCacheEntry {
  id: string;
  cacheType: string;
  description: string;
  sizeBytes: number;
  created: string;
  lastUsed: string;
  inUse: boolean;
  shared: boolean;
}

export interface DockerOverview {
  status: DockerStatus;
  usage: DockerUsage;
  images: DockerImage[];
  containers: DockerContainer[];
  volumes: DockerVolume[];
  buildCache: BuildCacheEntry[];
}

export type DockerAction =
  | { type: "stopContainer"; id: string }
  | { type: "removeContainer"; id: string; stopFirst?: boolean; volumes?: string[] }
  | { type: "removeImage"; id: string }
  | { type: "removeVolume"; name: string }
  | { type: "pruneBuildCache" };

export interface AffectedItem {
  label: string;
  detail: string;
  bytes: number | null;
}

export interface DockerStep {
  /** The exact argument vector that will run, starting with "docker". */
  command: string[];
  target: string;
  bytes: number | null;
}

/** A volume the container uses, offered for deletion alongside it. */
export interface VolumeChoice {
  name: string;
  bytes: number | null;
  composeProject: string | null;
  selected: boolean;
  /** Why it cannot be deleted with this container, if it cannot. */
  keptBecause: string | null;
}

export interface DockerActionPreview {
  /** Names this reviewed preview when executing it. */
  id: string;
  action: DockerAction;
  title: string;
  steps: DockerStep[];
  volumeChoices: VolumeChoice[];
  destructive: boolean;
  affected: AffectedItem[];
  effects: string[];
  warnings: string[];
  blocked: string | null;
  reclaimBytes: number | null;
  /** A name the person must type to confirm, when a volume is deleted. */
  confirmName: string | null;
}

export interface DockerActionResult {
  preview: DockerActionPreview;
  succeeded: boolean;
  output: string;
  error: string | null;
  record: CleanupRecord | null;
}

export type FindingLevel = "info" | "suggestion" | "warning";

export interface DiagnosticFinding {
  level: FindingLevel;
  title: string;
  detail: string;
  bytes: number | null;
}

// ---- WSL and Docker virtual disks (src-tauri/src/wsl) ----------------------

export type VirtualDiskKind = "distro" | "dockerData" | "dockerSystem";

export interface VirtualDisk {
  /** Stable id: `distro:{GUID}` or `docker:{file}`. */
  id: string;
  kind: VirtualDiskKind;
  /** The distribution's name, or "Docker Desktop data". */
  name: string;
  /** The registered WSL distribution, when there is one. */
  distro: string | null;
  /** The .vhdx file. */
  path: string;
  fileBytes: number;
  /** Space on the drive (less than fileBytes when sparse). */
  allocatedBytes: number;
  sparse: boolean;
  /** null when not known (Docker disks, or WSL did not answer). */
  running: boolean | null;
  isDefault: boolean;
  /** Space Linux uses inside, when it could be measured. */
  usedBytes: number | null;
  /** allocatedBytes minus usedBytes, when usedBytes is known. */
  reclaimableBytes: number | null;
  /** How usedBytes was found, or why it is unknown. */
  usageNote: string;
}

export interface WslOverview {
  /** false on macOS. */
  supported: boolean;
  disks: VirtualDisk[];
  totalBytes: number;
  reclaimableBytes: number;
  message: string | null;
}

export type CompactMethod = "compact" | "sparse";
export type CompactTool = "optimizeVhd" | "diskpart" | "wslManage";

export interface CompactStep {
  label: string;
  /** Program and arguments exactly as run; `<script>` stands for the script file. */
  command: string[];
  /** Runs as administrator after a UAC prompt. */
  elevated: boolean;
  /** The script's full text, for an administrator step. */
  script: string | null;
}

export interface CompactPreview {
  id: string;
  disk: VirtualDisk;
  method: CompactMethod;
  tool: CompactTool | null;
  title: string;
  steps: CompactStep[];
  effects: string[];
  warnings: string[];
  /** Set when this cannot run; show the reason instead of a confirm button. */
  blocked: string | null;
  /** The name to type to confirm. */
  confirmName: string;
  beforeBytes: number;
  estimatedReclaimBytes: number | null;
}

export interface CompactResult {
  preview: CompactPreview;
  succeeded: boolean;
  beforeBytes: number;
  afterBytes: number;
  freedBytes: number;
  output: string;
  error: string | null;
  record: CleanupRecord;
}

// ---- Developer tools analysis (src-tauri/src/devtools) ---------------------

export type ItemState = "current" | "stale" | "orphaned" | "superseded" | "info";

export interface ToolItem {
  label: string;
  path: string | null;
  bytes: number;
  detail: string;
  state: ItemState;
  lastUsedMs: number | null;
  /** Present when the item can be cleaned up through Recommendations. */
  recommendationId: string | null;
}

export interface ToolSection {
  title: string;
  description: string;
  items: ToolItem[];
}

export interface ToolReport {
  id: string;
  name: string;
  detected: boolean;
  version: string | null;
  totalBytes: number;
  summary: string;
  sections: ToolSection[];
}

export interface DevToolsReport {
  generatedAtMs: number;
  tools: ToolReport[];
  reclaimableBytes: number;
}

// ---- Assistant (src-tauri/src/assistant) -----------------------------------

export type AssistantProvider = "anthropic" | "openai" | "openrouter";

export interface ModelInfo {
  id: string;
  label: string;
}

export interface ProviderStatus {
  id: AssistantProvider;
  label: string;
  configured: boolean;
  keySource: "keychain" | "environment" | null;
  /** The only host questions and the key are sent to. */
  host: string;
  keyPrefix: string;
  /** Environment variable read when no key is stored. */
  envVar: string;
  consoleUrl: string;
  /** A fixed model list, or empty when models are listed by the provider. */
  models: ModelInfo[];
}

export interface AssistantStatus {
  providers: ProviderStatus[];
}

export interface AssistantReply {
  text: string;
  highlighted: string[];
  toolsUsed: string[];
  provider: AssistantProvider;
  model: string;
  stopReason: string;
}

export type ChatEntry =
  | { role: "user"; text: string }
  | { role: "assistant"; reply: AssistantReply }
  | { role: "error"; text: string };

/** The installed app a folder belongs to, with its own icon. */
export interface AppBadge {
  name: string;
  /** PNG data URL rendered from the installed app. */
  icon: string;
}

/** One of an app's folders in ~/Library. */
export interface AppDataLocation {
  path: string;
  /** The Library folder it lives in, such as "Caches". */
  kind: string;
  bytes: number;
}

export interface AppFootprint {
  name: string;
  bundleId: string;
  appPath: string;
  /** Null for apps on the read-only system volume. */
  appBytes: number | null;
  dataBytes: number;
  dataModifiedMs: number | null;
  locations: AppDataLocation[];
  /** Windows: the publisher from the uninstall entry; null on macOS. */
  publisher: string | null;
  /** Windows: the installed version; null on macOS. */
  version: string | null;
  /**
   * Windows: the exact command Uninstall starts (the program's own
   * uninstaller). Null when Uninstall opens Settings > Apps instead, and on macOS.
   */
  uninstallCommand: string | null;
  /** Windows: a Microsoft Store app, which Windows removes when asked. */
  storeApp: boolean;
}

/**
 * What Uninstall did on Windows: started the program's uninstaller, removed
 * the Store app, opened Settings at the Store app's own page (Windows would
 * not remove it here), or opened Settings > Installed apps.
 */
export type UninstallOutcome = "uninstaller" | "removed" | "settingsApp" | "settings";

/** Sandbox data named for an app that is no longer installed. */
export interface Leftover {
  name: string;
  path: string;
  kind: string;
  bytes: number;
  modifiedMs: number | null;
}

export interface AppStorageReport {
  apps: AppFootprint[];
  leftovers: Leftover[];
  /** False when no scan covers ~/Library; data sizes are then zero. */
  dataScanned: boolean;
}

// ---- Duplicates ------------------------------------------------------------

export interface DuplicateFile {
  path: string;
  modifiedMs: number | null;
  /** The copy DiskPilot suggests keeping; exactly one per group. */
  keep: boolean;
}

export interface DuplicateGroup {
  /** SHA-256 of the contents. */
  id: string;
  name: string;
  /** Size of each copy. */
  bytes: number;
  files: DuplicateFile[];
  reclaimableBytes: number;
  /** Some copies are APFS clones that share storage. */
  sharesStorage: boolean;
}

export interface DuplicateReport {
  root: string;
  minBytes: number;
  startedAtMs: number;
  finishedAtMs: number;
  filesExamined: number;
  bytesHashed: number;
  groups: DuplicateGroup[];
  reclaimableBytes: number;
  truncated: boolean;
  cancelled: boolean;
  unreadable: number;
}

export interface DuplicateProgress {
  phase: "listing" | "comparing";
  filesExamined: number;
  bytesHashed: number;
  bytesToHash: number;
  current: string | null;
}

// ---- Credentials in AI transcripts ------------------------------------------

export interface SecretMatch {
  kind: string;
  /** Prefix and last four characters only. */
  masked: string;
  line: number;
  occurrences: number;
}

export interface TranscriptFinding {
  agent: string;
  path: string;
  bytes: number;
  modifiedMs: number | null;
  matches: SecretMatch[];
}

export interface SecretsReport {
  generatedAtMs: number;
  filesChecked: number;
  bytesChecked: number;
  agents: string[];
  findings: TranscriptFinding[];
  cancelled: boolean;
}

/** Work DiskPilot does on its own while it runs. Off until turned on. */
export interface Schedule {
  rescan: "off" | "daily" | "weekly";
  reminder: boolean;
  lastReminderMs: number | null;
}

/** How completely a Windows system area could be measured without administrator rights. */
export type Measured = "complete" | "partial" | "unavailable";

/**
 * A Windows system area DiskPilot reports but never removes (the hibernation
 * file, Windows.old, the update cache, WinSxS…), with the Windows tool or
 * command that reclaims it. From `get_system_extras`; empty on macOS.
 */
export interface SystemExtra {
  id: string;
  label: string;
  paths: string[];
  /** A lower bound when `measured` is "partial"; 0 when "unavailable". */
  bytes: number;
  measured: Measured;
  explanation: string;
  sizeNote: string | null;
  howToReclaim: string;
  command: string | null;
  checkCommand: string | null;
  settingsUri: string | null;
  needsAdmin: boolean;
}

/** The email this Mac signed up with on first launch. */
export interface Signup {
  email: string;
  signedUpAtMs: number;
  /** Whether diskpilot.live has received it (it is sent later when offline). */
  sent: boolean;
  /** The version diskpilot.live last received; reported again after an update. */
  sentVersion?: string;
}

// ---- AI agents ---------------------------------------------------------------

export type PermissionKind = "mode" | "allow" | "ask" | "deny" | "trust" | "hook";

export interface AgentPermission {
  /** Set when DiskPilot can remove the rule. */
  id: string | null;
  kind: PermissionKind;
  label: string;
  value: string;
  source: string;
  /** Why it deserves a look, if it does. */
  risk: string | null;
}

export interface AgentConnection {
  id: string;
  name: string;
  transport: string;
  target: string;
  scope: string;
  enabled: boolean;
  source: string;
}

export interface AgentPlugin {
  id: string;
  name: string;
  publisher: string | null;
  version: string | null;
  /** null when DiskPilot cannot tell or change it. */
  enabled: boolean | null;
  bytes: number;
  lastUsedMs: number | null;
  path: string | null;
  kind: "plugin" | "extension";
}

export type SkillOrigin = "user" | "plugin" | "builtIn";
export type SkillState = "active" | "inactive" | "unknown";

export interface AgentSkill {
  id: string;
  name: string;
  description: string;
  path: string;
  bytes: number;
  origin: SkillOrigin;
  plugin: string | null;
  lastUsedMs: number | null;
  uses: number | null;
  state: SkillState;
  recommendationId: string | null;
}

export interface AgentReport {
  id: string;
  name: string;
  detected: boolean;
  version: string | null;
  permissions: AgentPermission[];
  connections: AgentConnection[];
  plugins: AgentPlugin[];
  skills: AgentSkill[];
  cleanup: ToolItem[];
  usageNote: string;
  totalBytes: number;
}

export interface DisconnectedServer {
  id: string;
  agent: string;
  name: string;
  scope: string;
  atMs: number;
}

/** Whether an agent can use DiskPilot's own MCP server (src-tauri/src/agents/connect.rs). */
export interface DiskPilotLink {
  agent: string;
  connected: boolean;
  /** The entry runs another copy of DiskPilot; connecting again points it here. */
  outdated: boolean;
  /** The config file, with ~ for the home folder. */
  file: string;
}

export interface AgentsReport {
  generatedAtMs: number;
  agents: AgentReport[];
  disconnected: DisconnectedServer[];
  diskpilot: DiskPilotLink[];
}

// ---- Keys & secrets (src-tauri/src/keyfiles.rs) --------------------------------

export type KeyKind =
  | "sshKey"
  | "privateKey"
  | "keyBundle"
  | "certificate"
  | "envFile"
  | "cloudCredentials"
  | "passwordDatabase";

export type KeyRiskKind = "othersCanRead" | "easyToShare" | "inGitProject" | "copies" | "old";

export interface KeyRisk {
  kind: KeyRiskKind;
  text: string;
  /** Worth fixing, as opposed to good to know. */
  serious: boolean;
}

export interface KeyLabel {
  provider: string;
  note: string;
}

export interface KeyFile {
  path: string;
  name: string;
  kind: KeyKind;
  kindLabel: string;
  bytes: number;
  modifiedMs: number | null;
  label: KeyLabel | null;
  risks: KeyRisk[];
  canFixPermissions: boolean;
}

export interface KeysReport {
  generatedAtMs: number;
  files: KeyFile[];
  scanned: boolean;
  scannedAtMs: number | null;
}
