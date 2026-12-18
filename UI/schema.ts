export type Metric = "storage" | "memory" | "cpu";
export type Page = "map" | "plan" | "rules" | "history" | "settings";
export type Mode = "flow" | "matrix" | "list";
export type FilterKey =
  | "owner"
  | "folder"
  | "project"
  | "workspace"
  | "kind"
  | "role"
  | "age"
  | "frequency"
  | "safety"
  | "manager"
  | "volume"
  | "purpose"
  | "confidence"
  | "regeneration"
  | "entity";
export type Classification = {
  id: string;
  entity: "project" | "application" | "folder" | "tool" | "process" | "system";
  workspace?: string;
  category?: string;
  workspaceID?: string;
  manager?: string;
  volume?: string;
  purpose: string;
  confidence: "高" | "中" | "低";
  evidence: string[];
  regeneration?: string;
};
export type Cleanup = "build" | "cache" | "dependencies" | "derived";
export type Pressure = "normal" | "warning" | "critical" | "unknown";
export type InactiveBytes = {
  atLeast7d: number;
  atLeast30d: number;
  atLeast90d: number;
  atLeast180d: number;
  unknown: number;
};
export type DataItem = {
  classification?: Classification;
  inactiveBytes?: InactiveBytes;
  id: string;
  owner: string;
  name: string;
  folder: string;
  path: string;
  kind: string;
  device: number;
  bytes: number;
  files: number;
  shared: number;
  logical: number;
  days: number;
  dayMask?: number;
  recent: number;
  accessed?: number;
  modified?: number;
  lastUse?: number;
  useCount?: number;
  cleanup?: Cleanup;
  errors: number;
  partial: boolean;
  identity?: { isDir: boolean };
  delta?: number;
};
export type Disk = { name: string; root: string; total: number; free: number; device: number };
export type Change = { label: string; before: number; after: number; delta: number };
export type Comparison = {
  owners: Change[];
  kinds: Change[];
  before: number;
  after: number;
  partial: boolean;
  differentScope: boolean;
};
export type Scan = {
  at: number;
  elapsed: number;
  items: DataItem[];
  volumes: Disk[];
  files: number;
  skipped: number;
  links: number;
  roots: string[];
  automaticFolders?: string[];
  discoveredFolders?: string[];
  linkedFolders?: { id: string; folder: string; targets: string[] }[];
  indexVersion?: number;
  unavailable: string[];
  previous?: number;
  comparison?: Comparison;
};
export type ProcessRow = {
  classification?: Classification;
  pid: number;
  parent: number;
  start: number;
  name: string;
  owner: string;
  role: string;
  memory: number;
  cpu?: number;
  projectName?: string;
  adjustable: boolean;
  terminable: boolean;
  limited: boolean;
};
export type Live = {
  at: number;
  physical: number;
  used: number;
  wired: number;
  compressed: number;
  swap: number;
  swapOut: number;
  pressure: Pressure;
  free: number;
  total: number;
  cpu?: number;
  cores: number[];
  rows: ProcessRow[];
  skipped: number;
};
export type Point = {
  at: number;
  pressure: Pressure;
  swap: number;
  free?: number;
  memory?: number;
  cpu?: number;
  front?: string;
  identities?: Record<string, string>;
  workspaces?: Record<string, { memory: number; cpu?: number }>;
  memoryTop: Record<string, number>;
  cpuTop: Record<string, number>;
};
export type Evidence = {
  normal: number;
  warning: number;
  critical: number;
  source: string;
  groups: {
    owner: string;
    peak: number;
    normalMedian?: number;
    warningMedian?: number;
    observations: number;
    highCount: number;
    peakAt: number;
  }[];
};
export type ExternalStorageKind = "ssd" | "cloud";
export type ExternalStorage = {
  id: string;
  name: string;
  kind: ExternalStorageKind;
  path: string;
  provider?: string;
  symlink?: boolean;
};
export type DetectedStorage = {
  name: string;
  kind: ExternalStorageKind;
  path: string;
  free?: number;
  total?: number;
  provider?: string;
  supportsEvict?: boolean;
};
export type Settings = {
  folders: string[];
  ignore: string[];
  automaticSelection?: string[];
  externalStorages?: ExternalStorage[];
  guardHistory: boolean;
  pins?: string[];
  interval: number;
  age: number;
  notify: boolean;
  menu: boolean;
  autoUpdate: boolean;
  language?: "auto" | "en" | "zh" | "ja";
};
export type UpdateState = {
  status: "idle" | "unconfigured" | "checking" | "up-to-date" | "available" | "downloading" | "error";
  version?: string;
  build?: number;
  notes?: string;
  message?: string;
};
export type Trigger =
  | "storage"
  | "free"
  | "memoryFree"
  | "pressure"
  | "cpu"
  | "memoryDelta"
  | "freeDelta"
  | "storageDelta"
  | "schedule";
export type RuleAction = "notify" | "throttle" | "quit" | "trash" | "delete" | "command";
export type ScheduleKind = "daily" | "interval";
export type SuggestedRule = {
  trigger: Trigger;
  target: string;
  owner?: string;
  action: RuleAction;
  label: string;
  threshold?: number;
  windowMinutes?: number;
  actionMinAgeDays?: number;
};
export type Advice = {
  id: string;
  type: "storage" | "memory" | "cpu" | "inspect" | "free";
  title: string;
  reason: string;
  next: string;
  owner?: string;
  kind?: string;
  itemIDs: string[];
  bytes?: number;
  pid?: number;
  signal?: string;
  confidence?: string;
  suggestedRule?: SuggestedRule;
  command?: string;
  tradeoff?: string;
  sourceUrl?: string;
  sourceLabel?: string;
  strategic?: boolean;
};
export type Rule = {
  id: string;
  trigger: Trigger;
  target: string;
  threshold: number;
  seconds: number;
  enabled: boolean;
  action: RuleAction;
  windowMinutes?: number;
  scheduleKind?: ScheduleKind;
  scheduleHour?: number;
  scheduleMinute?: number;
  intervalMinutes?: number;
  actionTarget?: string;
  actionOwner?: string;
  actionOwnerID?: string;
  actionMinAgeDays?: number;
  actionCommand?: string;
  last?: number;
  storageOwner?: string;
  ownerID?: string;
};
export type Activity = {
  id: string;
  at: number;
  action: string;
  target: string;
  message: string;
  bytes?: number;
  record?: { source: string; destination: string };
  restored: boolean;
  purged: boolean;
  failed: boolean;
};
export type Limit = { pid: number; start: number; owner: string; name: string; until: number; rule?: string };
export type SimulatorDevice = {
  udid: string;
  name: string;
  runtime: string;
  state: string;
  available: boolean;
  bytes: number;
};
export type Review = {
  lines: { item: DataItem; warning: string; block?: string }[];
  bytes: number;
  canProceed: boolean;
};
export type Progress = { location: string; completed: number; total: number; files: number };
export type Folder = {
  inactiveBytes: InactiveBytes;
  id: string;
  path: string;
  name: string;
  bytes: number;
  directory: boolean;
  accessed?: number;
  modified?: number;
  files: number;
  errors: number;
};
export type Contents = { itemID: string; components: string[]; rows: Folder[]; total: number; skipped: number };
export type Snapshot = {
  locale?: "en" | "zh" | "ja";
  home: string;
  storePath: string;
  guardAvailable: boolean;
  chip: string;
  computer: string;
  computerIcon?: string;
  appVersion: string;
  update: UpdateState;
  scan?: Scan;
  live?: Live;
  settings: Settings;
  rules: Rule[];
  usage: { last: Record<string, number>; counts: Record<string, number> };
  plans: Record<Metric, Advice[]>;
  events: Activity[];
  limits: Limit[];
  simulators?: SimulatorDevice[];
  detectedStorages?: DetectedStorage[];
  samples: Point[];
  guardPoints: Point[];
  evidence: Evidence;
  icons: Record<string, string>;
};
export type Filter = { key: FilterKey; value: string; id?: string; members?: ReadonlySet<string> };
export type ViewState = {
  page: Page;
  metric: Metric;
  planMetric: Metric;
  mode: Mode;
  chartPage?: { members?: number; left?: number; right?: number };
  left: FilterKey;
  right: FilterKey;
  filters: Filter[];
  search: string;
  device: number;
  cleanupOnly: boolean;
  age: number;
  trend: number;
  swapCurve: boolean;
  limit: number;
  sort: string;
  reversed: boolean;
  collapsed: boolean;
  focus?: string;
  frozen: boolean;
};
export type Event =
  | { type: "init"; payload: Snapshot }
  | { type: "sample"; payload: Live }
  | { type: "scan"; payload: Scan }
  | { type: "progress"; payload: Progress | null }
  | { type: "refresh"; payload: Partial<Snapshot> }
  | { type: "message" | "failure"; payload: string }
  | { type: "review"; payload: Review }
  | { type: "contents"; payload: Contents }
  | { type: "navigate"; payload: string }
  | { type: "show-plan"; payload: Metric }
  | { type: "done"; payload: { message: string; page?: Page } }
  | { type: "purging"; payload: boolean }
  | { type: "inspect-item"; payload: string }
  | { type: "inspect-process"; payload: ProcessRow }
  | { type: "reviewing"; payload: string[] }
  | { type: "external-storage-added"; payload?: string | { id?: string; storageId?: string } }
  | { type: "update"; payload: UpdateState };

declare global {
  interface Window {
    ipc?: { postMessage: (message: string) => void };
    webkit?: { messageHandlers?: { host?: { postMessage: (message: object) => void } } };
    strataEvent: (event: Event) => void;
  }
}
export function send(type: string, values: Record<string, unknown> = {}) {
  const payload = { type, ...values };
  if (window.ipc?.postMessage) {
    window.ipc.postMessage(JSON.stringify(payload));
  } else {
    window.webkit?.messageHandlers?.host?.postMessage(payload);
  }
}
