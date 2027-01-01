import {
  ALERT_COLUMN_OPTIONS,
  ALERT_SPEED_OPTIONS,
  DEFAULT_PROCESS_VIEW,
  HISTORY_WINDOWS,
  LAYOUT_MODES,
  PROCESS_VIEWS,
  PROCESS_VIEW_DESCRIPTIONS,
  ROLLING_INTERVAL_OPTIONS,
  advancedDocumentApplyAllowed,
  alertDwellMs,
  brokenSettingsControls,
  availableSettingsTabs,
  buildFilesystemSparklineSeries,
  deriveStatusAlerts,
  describeDiskCoverage,
  describeFilesystemFreshness,
  describeImportPlan,
  describeIoSummary,
  describeOtelCoverage,
  describeSamplerHealth,
  disabledMetricsFromSelection,
  effectiveAlertColumns,
  evaluateSampleStaleness,
  exportFilenameFrom,
  fallbackWindowKey,
  formatCount,
  describeGpuAdapter,
  formatGpuPercent,
  displaySensors,
  formatFanValue,
  formatSensorThreshold,
  formatSensorValue,
  formatSwapBytes,
  formatThermalExtraChips,
  gpuColumnVisible,
  gpuPercentSortValue,
  groupMetricRegistry,
  groupProcessesByApp,
  groupSensorsByChip,
  groupSensorsForDisplay,
  classifySensorSubsystem,
  isCockpitLayout,
  isCoreLikeSensor,
  isTemperatureSensor,
  formatPressureValue,
  formatResourceAttributes,
  historyWindowFor,
  isValidImportPlan,
  ladderCapabilityFrom,
  liveSampleDrivesTiles,
  liveSampleEntersHistory,
  metricFamilyKeys,
  moveWithinTabRow,
  naturalProcessSort,
  normalizeHistorySamples,
  otelCapabilityFrom,
  paginateStatusAlerts,
  parseResourceAttributes,
  parseThermalExtraChips,
  partitionFilesystems,
  pressureMaximum,
  processCounterText,
  processViewFor,
  displayedProcessSort,
  sensorBarPercent,
  sensorCardBarPercent,
  sensorEffectiveLimits,
  sensorHeadroomC,
  sensorHeadroomTier,
  sensorIdentityKey,
  sensorRatePerMin,
  sensorScalePercent,
  sensorSeverity,
  sensorThermalTier,
  sensorThermalTierLabel,
  settingsIntegrityErrors,
  settingsPutPayload,
  shortCoreLabel,
  shouldFetchCoverage,
  sortProcessRows,
  sortSensorsByTemperature,
  sortSensorsForView,
  summarizeSensors,
  THERMAL_TOP_CARD_LIMIT,
  thermalCapabilityFrom,
  alertsCapabilityFrom,
  interfacesCapabilityFrom,
  exportCapabilityFrom,
  modeCapabilityFrom,
  validateAlertSettings,
  validateExportSettings,
  validateRuntimeMode,
  describeAlertStatus,
  moveSettingsTab,
  resolveSettingsTab,
  resolveTabInRow,
  validateFilesystemSettings,
  validateOtelSettings,
  validateRetentionLadder,
  validateFanSettings,
  validateThermalSettings,
  createSettingsFetch,
} from "./ladder-rules.js";

const DEFAULT_POLL_MS = 1500;
// How many processes a sample keeps, live and in history. These three mirror
// the daemon (tinytop-store DEFAULT_/MIN_/MAX_TOP_PROCESS_COUNT) and the
// `min`/`max` on #daemon-top-process-count; tests/dashboard-process-views.test.ts
// fails when any copy drifts.
const DEFAULT_TOP_PROCESS_COUNT = 12;
const MIN_TOP_PROCESS_COUNT = 1;
const MAX_TOP_PROCESS_COUNT = 50;
const DASHBOARD_URL = new URL(window.location.href);
const MAX_HISTORY_PAGE_SIZE = 10_000;
const MAX_HISTORY_PAGE_COUNT = 8;
const MAX_HISTORY_RENDER_SAMPLES = 1_200;
const MAX_VISIBLE_HISTORY = 80;
const MIN_VISIBLE_BAR_SAMPLES = 12;
const MIN_STACKED_BAR_WIDTH = 12;
const BAR_CHART_SIDE_PADDING = 70;
const STORAGE_KEYS = {
  theme: "tinytop.theme",
  layout: "tinytop.layout",
  alertColumns: "tinytop.alertColumns",
  alertSpeed: "tinytop.alertSpeed",
  thermalRollSec: "tinytop.thermalRollSec",
  secondaryRollSec: "tinytop.secondaryRollSec",
  graphMode: "tinytop.graphMode",
  historyWindow: "tinytop.historyWindow",
  visibleSeries: "tinytop.visibleSeries",
  processFilter: "tinytop.processFilter",
  processSort: "tinytop.processSort",
  processView: "tinytop.processView",
  processGroupMode: "tinytop.processGroupMode",
  processDensity: "tinytop.processDensity",
  filesystemShowSystem: "tinytop.filesystemShowSystem",
  thermalViewMode: "tinytop.thermalViewMode",
  thermalSortMode: "tinytop.thermalSortMode",
  thermalCollapsed: "tinytop.thermalCollapsed",
  lastSection: "tinytop.lastSection",
  settingsTab: "tinytop.settingsTab",
  // One object keyed by parent tab, not one key per row: the Metrics row is
  // built from the daemon's registry, so its members are not known in advance.
  settingsSubTabs: "tinytop.settingsSubTabs",
};
const THEMES = new Set(["midnight", "matrix", "aurora", "solar", "ember", "thermal"]);
const LAYOUT_SET = new Set(LAYOUT_MODES);
const ALERT_COLUMNS_SET = new Set(ALERT_COLUMN_OPTIONS);
const ALERT_SPEED_SET = new Set(ALERT_SPEED_OPTIONS);
const ROLLING_INTERVAL_SET = new Set(ROLLING_INTERVAL_OPTIONS);
const THERMAL_VIEW_MODES = new Set(["cards", "grouped", "trends", "arcs", "leds"]);
const THERMAL_SORT_MODES = new Set(["headroom", "temp"]);
const THERMAL_HISTORY_MAX_POINTS = 40;
const COCKPIT_THERMAL_SLIDES = ["Hottest", "CPU Heatmap", "LED Meters", "Power & Board"];
const COCKPIT_SECONDARY_SLIDES = ["Filesystems", "Disk & Net I/O", "PSI & Runtime"];
const THEME_ALIASES = new Map([
  ["dark", "midnight"],
  ["light", "solar"],
]);
const IS_EMBED_VIEW = DASHBOARD_URL.pathname.endsWith("/embed") || DASHBOARD_URL.searchParams.get("embed") === "1";
const REQUESTED_THEME = normalizeThemeRequest(DASHBOARD_URL.searchParams.get("theme"));
const REQUESTED_LAYOUT = (() => {
  const raw = (DASHBOARD_URL.searchParams.get("view") ?? DASHBOARD_URL.searchParams.get("layout") ?? "").trim().toLowerCase();
  if (raw === "cockpit") return "bento";
  return LAYOUT_SET.has(raw) ? raw : null;
})();
const GRAPH_MODES = {
  line: "Line graph",
  area: "Area graph",
  bar: "Bar graph",
  heatmap: "Heatmap",
  treemap: "Treemap",
};
const HISTORY_METRICS = [
  { key: "cpu", label: "CPU" },
  { key: "ram", label: "RAM" },
  { key: "swap", label: "SWAP" },
  { key: "load", label: "LOAD" },
];
const HISTORY_WINDOW_KEYS = new Set(Object.keys(HISTORY_WINDOWS));
const HISTORY_SERIES_KEYS = new Set(HISTORY_METRICS.map((metric) => metric.key));
// "rank" is the shown list's own order (ladder-rules.js, naturalProcessSort);
// it has no column header, so no header button can select it.
const PROCESS_SORT_KEYS = new Set(["rank", "pid", "cpu", "memory", "rss", "swap", "gpu"]);
const PROCESS_VIEW_KEYS = new Set(PROCESS_VIEWS);
const PROCESS_GROUP_MODES = new Set(["flat", "grouped"]);
const PROCESS_DENSITIES = new Set(["comfortable", "compact"]);

function normalizeThemeRequest(value) {
  if (!value) return null;
  const normalized = value.trim().toLowerCase();
  const mapped = THEME_ALIASES.get(normalized) ?? normalized;
  return THEMES.has(mapped) ? mapped : null;
}

// Derive the dashboard's mount prefix from the document location, so API calls
// resolve under ANY reverse-proxy sub-path (nginx /mon/, tutus /proxy/{id}/embed),
// not only the /embed leaf. Pure function of the pathname for testability:
// "/" and "/embed" → "", "/mon/" and "/mon/embed" → "/mon". A standalone
// sub-path mount must be served WITH a trailing slash (same rule the relative
// asset URLs already require) — nginx: `location /mon/ { ... }` + a /mon → /mon/
// redirect.
function dashboardBasePath(pathname) {
  let base = pathname
    .replace(/\/index\.html$/, "/") // a direct document URL mounts at its directory
    .replace(/\/embed$/, "/"); // the embed leaf mounts at its parent
  base = base.replace(/\/+$/, ""); // root and trailing slashes → bare prefix
  return base;
}

function apiPath(path) {
  const normalized = path.startsWith("/") ? path : `/${path}`;
  return `${dashboardBasePath(DASHBOARD_URL.pathname)}${normalized}`;
}

const DASHBOARD_UI_TOKEN =
  typeof document !== "undefined"
    ? document.querySelector?.('meta[name="tinytop-ui-token"]')?.getAttribute("content")?.trim() || ""
    : "";

if (DASHBOARD_UI_TOKEN && typeof window !== "undefined" && typeof window.fetch === "function") {
  const nativeFetch = window.fetch.bind(window);
  window.fetch = (input, init = undefined) => {
    const url = typeof input === "string" ? input : input?.url ?? "";
    const isLocalApi =
      url.startsWith("/") ||
      (typeof window.location?.origin === "string" && url.startsWith(window.location.origin));
    if (!isLocalApi) return nativeFetch(input, init);
    const headers = new Headers(
      init?.headers ?? (typeof Request !== "undefined" && input instanceof Request ? input.headers : undefined),
    );
    if (!headers.has("X-TinyTop-UI")) {
      headers.set("X-TinyTop-UI", DASHBOARD_UI_TOKEN);
    }
    return nativeFetch(input, { ...(init ?? {}), headers });
  };
}

function applyEmbedShellMode() {
  if (!IS_EMBED_VIEW) return;
  document.documentElement.dataset.embed = "true";
  document.body.dataset.embed = "true";
}

applyEmbedShellMode();

const DEFAULT_DAEMON_SETTINGS = {
  mode: "full",
  defaultTheme: "midnight",
  defaultLayout: "standard",
  defaultGraphMode: "line",
  pollIntervalMs: DEFAULT_POLL_MS,
  defaultHistoryWindow: "live",
  retentionHours: 72,
  rollupRetentionDays: 30,
  retentionLadder: {
    l1: { keepDays: 3 },
    l2: { keepDays: 30 },
    l3: { enabled: true, keepDays: 90 },
    l4: { enabled: true, keepDays: 730 },
    detailIntervalSec: 60,
    processFastKeepHours: 24,
    archive: {
      queryable: false,
      cold: false,
      coldAfterMonths: 12,
      directory: "",
    },
    diskCheck: {
      intervalMinutes: 60,
      minFreeBytes: 5 * 1024 * 1024 * 1024,
    },
  },
  otel: {
    enabled: false,
    endpoint: "http://127.0.0.1:4318/v1/metrics",
    protocol: "http/protobuf",
    intervalSec: 60,
    headersEnvVar: "TINYTOP_OTEL_HEADERS",
    serviceName: "tinytop",
    resourceAttributes: {},
    allSensors: false,
    disabledMetrics: [],
  },
  thermal: {
    enabled: false,
    extraChips: [],
  },
  filesystems: {
    includeContainerMounts: false,
    sampleChangeThresholdBytes: 1_073_741_824,
    sampleHeartbeatMinutes: 15,
  },
  alerts: {
    enabled: false,
    webhookUrl: "",
    headersEnvVar: "TINYTOP_ALERT_WEBHOOK_HEADERS",
    consecutiveTicks: 3,
    cooldownSec: 300,
    notifyRecovery: true,
    disks: true,
    temperature: false,
  },
  interfaces: {
    mcpEnabled: true,
    externalApiEnabled: true,
  },
  export: {
    enabled: false,
    intervalSec: 300,
    windowSec: 300,
    format: "jsonl",
    compression: "gzip",
    destination: "local",
    localDir: "",
    prefix: "tinytop",
    s3Endpoint: "",
    s3Region: "us-east-1",
    s3Bucket: "",
    s3AccessKeyEnv: "TINYTOP_S3_ACCESS_KEY_ID",
    s3SigningKeyEnv: "TINYTOP_S3_SECRET_ACCESS_KEY",
    s3PathStyle: true,
    azureAccount: "",
    azureContainer: "",
    azureSasEnv: "TINYTOP_AZURE_BLOB_SAS",
    scpTarget: "",
    scpPort: 22,
    scpIdentityFile: "",
  },
  targetDatabaseBytes: 128 * 1024 * 1024,
  topProcessCount: DEFAULT_TOP_PROCESS_COUNT,
  redactionDefault: false,
  thresholds: {
    cpuWarn: 80,
    cpuCritical: 95,
    memoryWarn: 85,
    memoryCritical: 95,
    diskWarn: 85,
    diskCritical: 95,
    loadWarn: 80,
    loadCritical: 100,
    pressureWarn: 10,
    pressureCritical: 25,
  },
  enabledSections: {
    status: true,
    overview: true,
    gpu: true,
    thermals: true,
    history: true,
    filesystem: true,
    pressure: true,
    processes: true,
  },
};
const THRESHOLD_PRESETS = {
  balanced: {
    cpuWarn: 80,
    cpuCritical: 95,
    memoryWarn: 85,
    memoryCritical: 95,
    diskWarn: 85,
    diskCritical: 95,
    loadWarn: 80,
    loadCritical: 100,
    pressureWarn: 10,
    pressureCritical: 25,
  },
  conservative: {
    cpuWarn: 90,
    cpuCritical: 98,
    memoryWarn: 90,
    memoryCritical: 98,
    diskWarn: 90,
    diskCritical: 98,
    loadWarn: 90,
    loadCritical: 100,
    pressureWarn: 20,
    pressureCritical: 40,
  },
  noisy: {
    cpuWarn: 60,
    cpuCritical: 80,
    memoryWarn: 70,
    memoryCritical: 85,
    diskWarn: 75,
    diskCritical: 90,
    loadWarn: 60,
    loadCritical: 85,
    pressureWarn: 5,
    pressureCritical: 15,
  },
};

const state = {
  paused: false,
  loading: false,
  timer: null,
  activeConfirmation: null,
  confirmationReturnFocus: null,
  activeTokenRequest: null,
  settingsReturnFocus: null,
  operatorDetailReturnFocus: null,
  historyChartInstance: null,
  pollMs: DEFAULT_POLL_MS,
  daemonSettings: cloneSettings(DEFAULT_DAEMON_SETTINGS),
  versionMetadata: null,
  settingsBaseline: cloneSettings(DEFAULT_DAEMON_SETTINGS),
  settingsDirty: false,
  settingsErrors: [],
  retentionLadderAvailable: false,
  otelAvailable: false,
  thermalAvailable: false,
  alertsAvailable: false,
  interfacesAvailable: false,
  exportAvailable: false,
  modeAvailable: false,
  metricsAvailable: false,
  settingsDocumentAvailable: false,
  activeSettingsTab: "general",
  pendingSettingsTab: null,
  // Secondary tab selection, remembered per parent tab.
  activeSettingsSubTabs: {},
  metricRegistry: [],
  unknownDisabledMetrics: [],
  advancedValidatedText: null,
  advancedValidationSucceeded: false,
  otelResourceAttributeErrors: [],
  theme: "midnight",
  layout: "standard",
  lastCockpitLayout: "bento",
  alertColumns: 3,
  alertSpeed: "priority",
  thermalRollSec: 0,
  secondaryRollSec: 0,
  cockpitAlertPage: 0,
  cockpitAlertElapsedMs: 0,
  cockpitAlertPaused: false,
  cockpitAlertHover: false,
  cockpitThermalSlide: 0,
  cockpitThermalElapsedMs: 0,
  cockpitThermalHover: false,
  cockpitSecondarySlide: 0,
  cockpitSecondaryElapsedMs: 0,
  cockpitSecondaryHover: false,
  cockpitProcSort: "cpu",
  cockpitCarouselTimer: null,
  graphMode: "line",
  historyWindowKey: "live",
  visibleSeries: new Set(HISTORY_METRICS.map((metric) => metric.key)),
  processFilter: "",
  processSort: naturalProcessSort(DEFAULT_PROCESS_VIEW),
  processCpuUnreliable: false,
  // Which of a sample's two lists the table shows. This is the user's choice;
  // a capture with no by-memory list is shown by CPU without changing it.
  processView: DEFAULT_PROCESS_VIEW,
  processGroupMode: "flat",
  expandedProcessGroups: new Set(),
  processDensity: "comfortable",
  filesystemShowSystem: false,
  thermalViewMode: "cards",
  thermalSortMode: "headroom",
  thermalCollapsed: false,
  thermalShowAll: false,
  thermalExpandedGroups: new Set(),
  thermalExpandedInitialized: false,
  thermalHistory: new Map(),
  thermalSessionMax: new Map(),
  renderedSensors: [],
  filesystemHistory: [],
  filesystemHistoryFetchedAtMs: 0,
  filesystemHistoryInFlight: false,
  samplerHealth: null,
  timelineDragging: false,
  lastSnapshot: null,
  lastSnapshotAtMs: null,
  historyCoverage: null,
  coverageInFlight: false,
  coverageFetchedAtMs: 0,
  historyEmptyMessage: null,
  historyMarkers: [],
  historyFetchToken: 0,
  lastOperatorResult: null,
  activeProcess: null,
  // The rows the process table last drew, so choosing a list redraws what is
  // on screen at once instead of waiting for the next poll.
  renderedProcesses: [],
  snapshots: [],
  selectedAtMs: null,
  history: {
    cpu: [],
    ram: [],
    swap: [],
    load: [],
  },
};

const elements = {
  statusMessage: document.querySelector("#status-message"),
  stalenessBanner: document.querySelector("#staleness-banner"),
  liveDot: document.querySelector("#live-dot"),
  liveLabel: document.querySelector("#live-label"),
  runtimeSummary: document.querySelector("#runtime-summary"),
  runtimeReason: document.querySelector("#runtime-reason"),
  runtimeOriginNotice: document.querySelector("#runtime-origin-notice"),
  daemonVersion: document.querySelector("#daemon-version"),
  hostName: document.querySelector("#host-name"),
  kernelName: document.querySelector("#kernel-name"),
  distroName: document.querySelector("#distro-name"),
  uptime: document.querySelector("#uptime"),
  cpuCores: document.querySelector("#cpu-cores"),
  cpuGauge: document.querySelector("#cpu-gauge"),
  cpuValue: document.querySelector("#cpu-value"),
  cpuSpark: document.querySelector("#cpu-spark"),
  ramGauge: document.querySelector("#ram-gauge"),
  ramValue: document.querySelector("#ram-value"),
  ramTotal: document.querySelector("#ram-total"),
  ramSpark: document.querySelector("#ram-spark"),
  swapGauge: document.querySelector("#swap-gauge"),
  swapValue: document.querySelector("#swap-value"),
  swapTotal: document.querySelector("#swap-total"),
  swapSpark: document.querySelector("#swap-spark"),
  loadGauge: document.querySelector("#load-gauge"),
  loadValue: document.querySelector("#load-value"),
  loadCapacity: document.querySelector("#load-capacity"),
  loadSpark: document.querySelector("#load-spark"),
  operatorStatus: document.querySelector("#operator-status"),
  operatorDetailButton: document.querySelector("#operator-detail-button"),
  operatorDetailDialog: document.querySelector("#operator-detail-dialog"),
  operatorDetailBody: document.querySelector("#operator-detail-body"),
  closeOperatorDetailButton: document.querySelector("#close-operator-detail-button"),
  operatorState: document.querySelector("#operator-state"),
  operatorSummary: document.querySelector("#operator-summary"),
  operatorAge: document.querySelector("#operator-age"),
  operatorOffender: document.querySelector("#operator-offender"),
  cpuPanel: document.querySelector("#cpu-panel"),
  ramPanel: document.querySelector("#ram-panel"),
  swapPanel: document.querySelector("#swap-panel"),
  loadPanel: document.querySelector("#load-panel"),
  gpuPanel: document.querySelector("#gpu-panel"),
  gpuCount: document.querySelector("#gpu-count"),
  gpuAdapters: document.querySelector("#gpu-adapters"),
  thermalPanel: document.querySelector("#thermal-panel"),
  thermalSummary: document.querySelector("#thermal-summary"),
  thermalCount: document.querySelector("#thermal-count"),
  thermalBody: document.querySelector("#thermal-body"),
  thermalBarLegend: document.querySelector("#thermal-bar-legend"),
  thermalResetPeakButton: document.querySelector("#thermal-reset-peak-button"),
  thermalGroups: document.querySelector("#thermal-groups"),
  fanReadings: document.querySelector("#fan-readings"),
  fanCards: document.querySelector("#fan-cards"),
  driveCapture: document.querySelector("#drive-capture"),
  thermalCollapseButton: document.querySelector("#thermal-collapse-button"),
  thermalModeButtons: [...document.querySelectorAll("[data-thermal-mode]")],
  thermalSortButtons: [...document.querySelectorAll("[data-thermal-sort]")],
  thermalExpandWrap: document.querySelector("#thermal-expand-wrap"),
  thermalExpandButton: document.querySelector("#thermal-expand-button"),
  loadOne: document.querySelector("#load-one"),
  loadContext: document.querySelector("#load-context"),
  threadCount: document.querySelector("#thread-count"),
  runnableCount: document.querySelector("#runnable-count"),
  rootUsed: document.querySelector("#root-used"),
  rootMount: document.querySelector("#root-mount"),
  runtimeKind: document.querySelector("#runtime-kind"),
  runtimeConfidence: document.querySelector("#runtime-confidence"),
  diskIoValue: document.querySelector("#disk-io-value"),
  diskIoDetail: document.querySelector("#disk-io-detail"),
  networkIoValue: document.querySelector("#network-io-value"),
  networkIoDetail: document.querySelector("#network-io-detail"),
  filesystemCount: document.querySelector("#filesystem-count"),
  filesystemCapturedAt: document.querySelector("#filesystem-captured-at"),
  filesystemList: document.querySelector("#filesystem-list"),
  filesystemShowSystem: document.querySelector("#filesystem-show-system"),
  filesystemShowSystemLabel: document.querySelector("#filesystem-show-system-label"),
  rootFilesystemCard: document.querySelector("#root-filesystem-card"),
  rootFilesystemName: document.querySelector("#root-filesystem-name"),
  rootFilesystemUsage: document.querySelector("#root-filesystem-usage"),
  rootFilesystemBar: document.querySelector("#root-filesystem-bar"),
  pressureList: document.querySelector("#pressure-list"),
  historyChart: document.querySelector("#history-chart"),
  timelineRail: document.querySelector("#timeline-rail"),
  historyCoverage: document.querySelector("#history-coverage"),
  historyOldest: document.querySelector("#history-oldest"),
  historyNewest: document.querySelector("#history-newest"),
  historyDbSize: document.querySelector("#history-db-size"),
  historyDbBudget: document.querySelector("#history-db-budget"),
  historyBudgetStatus: document.querySelector("#history-budget-status"),
  historyRollups: document.querySelector("#history-rollups"),
  historyLadderCoverage: document.querySelector("#history-ladder-coverage"),
  historyDiskPressure: document.querySelector("#history-disk-pressure"),
  infoDiskCheck: document.querySelector("#info-disk-check"),
  infoSamplerTick: document.querySelector("#info-sampler-tick"),
  infoSamplerMaintenance: document.querySelector("#info-sampler-maintenance"),
  infoSamplerLag: document.querySelector("#info-sampler-lag"),
  infoSamplerPoll: document.querySelector("#info-sampler-poll"),
  infoTiersUnavailable: document.querySelector("#info-tiers-unavailable"),
  infoServicesUnavailable: document.querySelector("#info-services-unavailable"),
  infoEventsEmpty: document.querySelector("#info-events-empty"),
  infoDaemonPid: document.querySelector("#info-daemon-pid"),
  infoDaemonBind: document.querySelector("#info-daemon-bind"),
  infoDaemonRuntime: document.querySelector("#info-daemon-runtime"),
  infoDaemonExecutable: document.querySelector("#info-daemon-executable"),
  infoDaemonDatabase: document.querySelector("#info-daemon-database"),
  historyArchiveStatus: document.querySelector("#history-archive-status"),
  historyOtelStatus: document.querySelector("#history-otel-status"),
  historyThermalStatus: document.querySelector("#thermal-status"),
  historyMarkerList: document.querySelector("#history-marker-list"),
  historySeriesInputs: Array.from(document.querySelectorAll("[data-history-series]")),
  sampleCount: document.querySelector("#sample-count"),
  processCount: document.querySelector("#process-count"),
  processRows: document.querySelector("#process-rows"),
  processTable: document.querySelector("#processes table"),
  processViewButtons: Array.from(document.querySelectorAll("#process-view [data-process-view]")),
  processGroupButtons: Array.from(document.querySelectorAll("#process-group-mode [data-process-group]")),
  processViewDescription: document.querySelector("#process-view-description"),
  processCpuWarning: document.querySelector("#process-cpu-warning"),
  processViewNotice: document.querySelector("#process-view-notice"),
  processPanel: document.querySelector("#processes"),
  processSearch: document.querySelector("#process-search"),
  processDensity: document.querySelector("#process-density"),
  processSortButtons: Array.from(document.querySelectorAll("[data-process-sort]")),
  processDetailDialog: document.querySelector("#process-detail-dialog"),
  processDetailTitle: document.querySelector("#process-detail-title"),
  processDetailBody: document.querySelector("#process-detail-body"),
  processDetailCommand: document.querySelector("#process-detail-command"),
  processDetailRedactedCommand: document.querySelector("#process-detail-redacted-command"),
  copyProcessCommandButton: document.querySelector("#copy-process-command-button"),
  processDetailPid: document.querySelector("#process-detail-pid"),
  processDetailParentPid: document.querySelector("#process-detail-parent-pid"),
  processDetailStartedAt: document.querySelector("#process-detail-started-at"),
  processDetailCpu: document.querySelector("#process-detail-cpu"),
  processDetailMemory: document.querySelector("#process-detail-memory"),
  processDetailRss: document.querySelector("#process-detail-rss"),
  processDetailSwap: document.querySelector("#process-detail-swap"),
  processDetailGpu: document.querySelector("#process-detail-gpu"),
  processDetailTrend: document.querySelector("#process-detail-trend"),
  closeProcessDetailButton: document.querySelector("#close-process-detail-button"),
  refreshButton: document.querySelector("#refresh-button"),
  pauseButton: document.querySelector("#pause-button"),
  themeButtons: Array.from(document.querySelectorAll("[data-theme-option]")),
  graphButtons: Array.from(document.querySelectorAll("[data-graph-mode]")),
  historyWindowButtons: Array.from(document.querySelectorAll("[data-history-window]")),
  settingsOpenButton: document.querySelector("#settings-open-button"),
  settingsDialog: document.querySelector("#settings-dialog"),
  settingsTabs: Array.from(document.querySelectorAll("[data-settings-tab]")),
  settingsPanels: Array.from(document.querySelectorAll("[data-settings-panel]")),
  closeSettingsButton: document.querySelector("#close-settings-button"),
  cancelSettingsButton: document.querySelector("#cancel-settings-button"),
  browserThemeSetting: document.querySelector("#browser-theme-setting"),
  browserLayoutSetting: document.querySelector("#browser-layout-setting"),
  browserAlertColumnsSetting: document.querySelector("#browser-alert-columns-setting"),
  browserAlertSpeedSetting: document.querySelector("#browser-alert-speed-setting"),
  browserThermalRollSetting: document.querySelector("#browser-thermal-roll-setting"),
  browserSecondaryRollSetting: document.querySelector("#browser-secondary-roll-setting"),
  browserGraphSetting: document.querySelector("#browser-graph-setting"),
  browserHistoryWindowSetting: document.querySelector("#browser-history-window-setting"),
  thresholdPreset: document.querySelector("#threshold-preset"),
  daemonDefaultTheme: document.querySelector("#daemon-default-theme"),
  daemonDefaultLayout: document.querySelector("#daemon-default-layout"),
  daemonDefaultGraph: document.querySelector("#daemon-default-graph"),
  layoutButtons: Array.from(document.querySelectorAll("[data-layout-option]")),
  fullscreenButton: document.querySelector("#fullscreen-button"),
  cockpitRoot: document.querySelector("#cockpit-root"),
  cockpitWorkspace: document.querySelector("#cockpit-workspace"),
  cockpitVersionTag: document.querySelector("#cockpit-version-tag"),
  cockpitLivePill: document.querySelector("#cockpit-live-pill"),
  cockpitLiveLabel: document.querySelector("#cockpit-live-label"),
  cockpitHostMeta: document.querySelector("#cockpit-host-meta"),
  cockpitIoChip: document.querySelector("#cockpit-io-chip"),
  cockpitSettingsButton: document.querySelector("#cockpit-settings-button"),
  cockpitPauseButton: document.querySelector("#cockpit-pause-button"),
  cockpitFullscreenButton: document.querySelector("#cockpit-fullscreen-button"),
  daemonDefaultWindow: document.querySelector("#daemon-default-window"),
  daemonPollError: document.querySelector("#daemon-poll-error"),
  daemonPollInterval: document.querySelector("#daemon-poll-interval"),
  daemonRetentionHours: document.querySelector("#daemon-retention-hours"),
  daemonRetentionHoursDerived: document.querySelector("#daemon-retention-hours-derived"),
  daemonRollupRetentionDays: document.querySelector("#daemon-rollup-retention-days"),
  daemonRollupRetentionDaysDerived: document.querySelector("#daemon-rollup-retention-days-derived"),
  daemonL1KeepDays: document.querySelector("#daemon-l1-keep-days"),
  daemonL2KeepDays: document.querySelector("#daemon-l2-keep-days"),
  daemonL3Enabled: document.querySelector("#daemon-l3-enabled"),
  daemonL3KeepDays: document.querySelector("#daemon-l3-keep-days"),
  daemonL4Enabled: document.querySelector("#daemon-l4-enabled"),
  daemonL4KeepDays: document.querySelector("#daemon-l4-keep-days"),
  daemonL4Forever: document.querySelector("#daemon-l4-forever"),
  daemonDetailIntervalSec: document.querySelector("#daemon-detail-interval-sec"),
  daemonFsChangeThresholdMib: document.querySelector("#daemon-fs-change-threshold-mib"),
  daemonFsHeartbeatMinutes: document.querySelector("#daemon-fs-heartbeat-minutes"),
  daemonProcessFastKeepHours: document.querySelector("#daemon-process-fast-keep-hours"),
  daemonArchiveQueryable: document.querySelector("#daemon-archive-queryable"),
  daemonArchiveCold: document.querySelector("#daemon-archive-cold"),
  daemonArchiveColdAfterMonths: document.querySelector("#daemon-archive-cold-after-months"),
  daemonArchiveDirectory: document.querySelector("#daemon-archive-directory"),
  daemonDiskCheckIntervalMinutes: document.querySelector("#daemon-disk-check-interval-minutes"),
  daemonDiskCheckMinFreeGib: document.querySelector("#daemon-disk-check-min-free-gib"),
  historyLadderSettingsGroup: document.querySelector("#history-ladder-settings-group"),
  historyLadderUnavailable: document.querySelector("#history-ladder-unavailable"),
  otelSettingsGroup: document.querySelector("#otel-settings-group"),
  metricsSettingsGroups: document.querySelector("#metrics-settings-groups"),
  metricsSettingsSubtabs: document.querySelector("#metrics-settings-subtabs"),
  advancedOtelSubTab: document.querySelector("#settings-subtab-advanced-otel"),
  advancedDocumentSubTab: document.querySelector("#settings-subtab-advanced-document"),
  metricsSettingsUnknown: document.querySelector("#metrics-settings-unknown"),
  metricsSettingsUnknownList: document.querySelector("#metrics-settings-unknown-list"),
  daemonOtelEnabled: document.querySelector("#daemon-otel-enabled"),
  daemonOtelEndpoint: document.querySelector("#daemon-otel-endpoint"),
  daemonOtelIntervalSec: document.querySelector("#daemon-otel-interval-sec"),
  daemonOtelHeadersEnvVar: document.querySelector("#daemon-otel-headers-env-var"),
  daemonOtelAllSensors: document.querySelector("#daemon-otel-all-sensors"),
  daemonOtelServiceName: document.querySelector("#daemon-otel-service-name"),
  daemonOtelResourceAttributes: document.querySelector("#daemon-otel-resource-attributes"),
  thermalSettingsGroup: document.querySelector("#thermal-settings-group"),
  driveSettingsGroup: document.querySelector("#drive-settings-group"),
  fanSettingsGroup: document.querySelector("#fan-settings-group"),
  daemonDriveNvme: document.querySelector("#daemon-drive-nvme"),
  daemonDriveSata: document.querySelector("#daemon-drive-sata"),
  daemonFanEnabled: document.querySelector("#daemon-fan-enabled"),
  daemonFanChips: document.querySelector("#daemon-fan-chips"),
  daemonThermalEnabled: document.querySelector("#daemon-thermal-enabled"),
  daemonThermalExtraChips: document.querySelector("#daemon-thermal-extra-chips"),
  webhookSettingsGroup: document.querySelector("#alerts-settings-group"),
  daemonAlertsEnabled: document.querySelector("#daemon-alerts-enabled"),
  daemonAlertsWebhookUrl: document.querySelector("#daemon-alerts-webhook-url"),
  daemonAlertsHeadersEnvVar: document.querySelector("#daemon-alerts-headers-env-var"),
  daemonAlertsConsecutiveTicks: document.querySelector("#daemon-alerts-consecutive-ticks"),
  daemonAlertsCooldownSec: document.querySelector("#daemon-alerts-cooldown-sec"),
  daemonAlertsNotifyRecovery: document.querySelector("#daemon-alerts-notify-recovery"),
  daemonAlertsDisks: document.querySelector("#daemon-alerts-disks"),
  daemonAlertsTemperature: document.querySelector("#daemon-alerts-temperature"),
  webhookTestButton: document.querySelector("#alerts-test-button"),
  webhookTestStatus: document.querySelector("#alerts-test-status"),
  webhookStatusLine: document.querySelector("#alerts-status-line"),
  packwatchAge: document.querySelector("#packwatch-age"),
  packwatchWarning: document.querySelector("#packwatch-warning"),
  packwatchRefreshButton: document.querySelector("#packwatch-refresh-button"),
  packwatchStatus: document.querySelector("#packwatch-status"),
  packwatchContent: document.querySelector("#packwatch-content"),
  packwatchSummary: document.querySelector("#packwatch-summary"),
  packwatchPolicy: document.querySelector("#packwatch-policy"),
  packwatchChecks: document.querySelector("#packwatch-checks"),
  packwatchChecksNote: document.querySelector("#packwatch-checks-note"),
  packwatchIncidents: document.querySelector("#packwatch-incidents"),
  packwatchIncidentsNote: document.querySelector("#packwatch-incidents-note"),
  packwatchTransitions: document.querySelector("#packwatch-transitions"),
  packwatchTransitionsNote: document.querySelector("#packwatch-transitions-note"),
  packwatchDelivery: document.querySelector("#packwatch-delivery"),
  interfacesSettingsGroup: document.querySelector("#interfaces-settings-group"),
  daemonMode: document.querySelector("#daemon-mode"),
  daemonInterfacesMcpEnabled: document.querySelector("#daemon-interfaces-mcp-enabled"),
  daemonInterfacesExternalApiEnabled: document.querySelector("#daemon-interfaces-external-api-enabled"),
  interfacesStatusLine: document.querySelector("#interfaces-status-line"),
  exportSettingsGroup: document.querySelector("#export-settings-group"),
  daemonExportEnabled: document.querySelector("#daemon-export-enabled"),
  daemonExportDestination: document.querySelector("#daemon-export-destination"),
  daemonExportFormat: document.querySelector("#daemon-export-format"),
  daemonExportCompression: document.querySelector("#daemon-export-compression"),
  daemonExportIntervalSec: document.querySelector("#daemon-export-interval-sec"),
  daemonExportWindowSec: document.querySelector("#daemon-export-window-sec"),
  daemonExportPrefix: document.querySelector("#daemon-export-prefix"),
  daemonExportLocalDir: document.querySelector("#daemon-export-local-dir"),
  daemonExportS3Endpoint: document.querySelector("#daemon-export-s3-endpoint"),
  daemonExportS3Region: document.querySelector("#daemon-export-s3-region"),
  daemonExportS3Bucket: document.querySelector("#daemon-export-s3-bucket"),
  daemonExportS3AccessKeyEnv: document.querySelector("#daemon-export-s3-access-key-env"),
  daemonExportS3SigningKeyEnv: document.querySelector("#daemon-export-s3-signing-key-env"),
  daemonExportS3PathStyle: document.querySelector("#daemon-export-s3-path-style"),
  daemonExportAzureAccount: document.querySelector("#daemon-export-azure-account"),
  daemonExportAzureContainer: document.querySelector("#daemon-export-azure-container"),
  daemonExportAzureSasEnv: document.querySelector("#daemon-export-azure-sas-env"),
  daemonExportScpTarget: document.querySelector("#daemon-export-scp-target"),
  daemonExportScpPort: document.querySelector("#daemon-export-scp-port"),
  daemonExportScpIdentityFile: document.querySelector("#daemon-export-scp-identity-file"),
  exportTestButton: document.querySelector("#export-test-button"),
  exportTestStatus: document.querySelector("#export-test-status"),
  advancedDocumentSettingsGroup: document.querySelector("#advanced-document-settings-group"),
  advancedSettingsUnavailable: document.querySelector("#advanced-settings-unavailable"),
  advancedSettingsDocument: document.querySelector("#advanced-settings-document"),
  validateAdvancedSettingsButton: document.querySelector("#validate-advanced-settings-button"),
  applyAdvancedSettingsButton: document.querySelector("#apply-advanced-settings-button"),
  daemonDbBudgetMib: document.querySelector("#daemon-db-budget-mib"),
  daemonTopProcessCount: document.querySelector("#daemon-top-process-count"),
  daemonIncludeContainerMounts: document.querySelector("#daemon-include-container-mounts"),
  daemonCpuWarn: document.querySelector("#daemon-cpu-warn"),
  daemonCpuCritical: document.querySelector("#daemon-cpu-critical"),
  daemonMemoryWarn: document.querySelector("#daemon-memory-warn"),
  daemonMemoryCritical: document.querySelector("#daemon-memory-critical"),
  daemonDiskWarn: document.querySelector("#daemon-disk-warn"),
  daemonDiskCritical: document.querySelector("#daemon-disk-critical"),
  daemonLoadWarn: document.querySelector("#daemon-load-warn"),
  daemonLoadCritical: document.querySelector("#daemon-load-critical"),
  daemonPressureWarn: document.querySelector("#daemon-pressure-warn"),
  daemonPressureCritical: document.querySelector("#daemon-pressure-critical"),
  daemonRedactionDefault: document.querySelector("#daemon-redaction-default"),
  daemonSectionStatus: document.querySelector("#daemon-section-status"),
  daemonSectionOverview: document.querySelector("#daemon-section-overview"),
  daemonSectionGpu: document.querySelector("#daemon-section-gpu"),
  daemonSectionThermals: document.querySelector("#daemon-section-thermals"),
  daemonSectionHistory: document.querySelector("#daemon-section-history"),
  daemonSectionFilesystem: document.querySelector("#daemon-section-filesystem"),
  daemonSectionPressure: document.querySelector("#daemon-section-pressure"),
  daemonSectionProcesses: document.querySelector("#daemon-section-processes"),
  settingsValidationSummary: document.querySelector("#settings-validation-summary"),
  settingsDirtyIndicator: document.querySelector("#settings-dirty-indicator"),
  exportSettingsButton: document.querySelector("#export-settings-button"),
  importSettingsButton: document.querySelector("#import-settings-button"),
  importSettingsFile: document.querySelector("#import-settings-file"),
  resetSettingsButton: document.querySelector("#reset-settings-button"),
  restoreDefaultSettingsButton: document.querySelector("#restore-default-settings-button"),
  effectiveSettingsReadout: document.querySelector("#effective-settings-readout"),
  saveSettingsButton: document.querySelector("#save-settings-button"),
  settingsStatus: document.querySelector("#settings-status"),
  historyPositionLabel: document.querySelector("#history-position-label"),
  historyStartLabel: document.querySelector("#history-start-label"),
  historyEndLabel: document.querySelector("#history-end-label"),
  historySampleValues: document.querySelector("#history-sample-values"),
  liveButton: document.querySelector("#live-button"),
  clearSessionButton: document.querySelector("#clear-session-button"),
  confirmationDialog: document.querySelector("#confirmation-dialog"),
  confirmationTitle: document.querySelector("#confirmation-title"),
  confirmationMessage: document.querySelector("#confirmation-message"),
  confirmationCancelButton: document.querySelector("#confirmation-cancel"),
  confirmationConfirmButton: document.querySelector("#confirmation-confirm"),
  settingsTokenDialog: document.querySelector("#settings-token-dialog"),
  settingsTokenForm: document.querySelector("#settings-token-form"),
  settingsTokenInput: document.querySelector("#settings-token-input"),
  settingsTokenError: document.querySelector("#settings-token-error"),
  settingsTokenCancelButton: document.querySelector("#settings-token-cancel"),
  sectionNodes: {
    overview: Array.from(document.querySelectorAll('[data-section="overview"]')),
    history: Array.from(document.querySelectorAll('[data-section="history"]')),
    filesystem: Array.from(document.querySelectorAll('[data-section="filesystem"]')),
    pressure: Array.from(document.querySelectorAll('[data-section="pressure"]')),
    processes: Array.from(document.querySelectorAll('[data-section="processes"]')),
  },
  sectionLinks: Array.from(document.querySelectorAll("[data-section-link]")),
};

function readStoredValue(key, fallback, allowed) {
  try {
    const value = window.localStorage.getItem(key);
    return value && allowed.has(value) ? value : fallback;
  } catch {
    return fallback;
  }
}

function readStoredOptionalValue(key, allowed) {
  try {
    const value = window.localStorage.getItem(key);
    return value && allowed.has(value) ? value : null;
  } catch {
    return null;
  }
}

function readStoredString(key, fallback = "") {
  try {
    return window.localStorage.getItem(key) ?? fallback;
  } catch {
    return fallback;
  }
}

function readStoredBoolean(key, fallback = false) {
  try {
    const value = window.localStorage.getItem(key);
    if (value === "true") return true;
    if (value === "false") return false;
    return fallback;
  } catch {
    return fallback;
  }
}

function readStoredJson(key, fallback) {
  try {
    const raw = window.localStorage.getItem(key);
    return raw ? JSON.parse(raw) : fallback;
  } catch {
    return fallback;
  }
}

function storeValue(key, value) {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // localStorage can be disabled; the controls should still work for the current session.
  }
}

function storeJson(key, value) {
  try {
    window.localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // localStorage can be disabled; the controls should still work for the current session.
  }
}

function cloneSettings(settings = DEFAULT_DAEMON_SETTINGS) {
  return {
    ...settings,
    thresholds: { ...settings.thresholds },
    enabledSections: { ...settings.enabledSections },
    retentionLadder: {
      ...settings.retentionLadder,
      l1: { ...settings.retentionLadder.l1 },
      l2: { ...settings.retentionLadder.l2 },
      l3: { ...settings.retentionLadder.l3 },
      l4: { ...settings.retentionLadder.l4 },
      archive: { ...settings.retentionLadder.archive },
      diskCheck: { ...settings.retentionLadder.diskCheck },
    },
    otel: {
      ...settings.otel,
      resourceAttributes: { ...(settings.otel?.resourceAttributes ?? {}) },
      disabledMetrics: [...(settings.otel?.disabledMetrics ?? [])],
    },
    ...(settings.driveTemps && { driveTemps: { ...settings.driveTemps } }),
    ...(settings.fans && { fans: { ...settings.fans, chips: [...(settings.fans.chips ?? [])] } }),
    thermal: {
      ...settings.thermal,
      extraChips: [...(settings.thermal?.extraChips ?? [])],
    },
    filesystems: {
      ...DEFAULT_DAEMON_SETTINGS.filesystems,
      ...(settings.filesystems ?? {}),
    },
    alerts: {
      ...DEFAULT_DAEMON_SETTINGS.alerts,
      ...(settings.alerts ?? {}),
    },
    interfaces: {
      ...DEFAULT_DAEMON_SETTINGS.interfaces,
      ...(settings.interfaces ?? {}),
    },
    export: {
      ...DEFAULT_DAEMON_SETTINGS.export,
      ...(settings.export ?? {}),
    },
  };
}

function normalizeThresholds(thresholds = {}) {
  return {
    ...DEFAULT_DAEMON_SETTINGS.thresholds,
    ...(thresholds ?? {}),
  };
}

function normalizeSettings(settings) {
  const fallback = cloneSettings(DEFAULT_DAEMON_SETTINGS);
  if (!settings || typeof settings !== "object") return fallback;

  const hasProvidedLadder = settings.retentionLadder != null;
  const providedLadder = settings.retentionLadder ?? {
    l1: { keepDays: Math.max(3, Math.ceil(Number(settings.retentionHours ?? fallback.retentionHours) / 24)) },
    l2: { keepDays: Math.max(7, Number(settings.rollupRetentionDays ?? fallback.rollupRetentionDays)) },
  };
  const defaultLadder = fallback.retentionLadder;
  const retentionLadder = {
    ...defaultLadder,
    ...providedLadder,
    l1: { ...defaultLadder.l1, ...(providedLadder.l1 ?? {}) },
    l2: { ...defaultLadder.l2, ...(providedLadder.l2 ?? {}) },
    l3: { ...defaultLadder.l3, ...(providedLadder.l3 ?? {}) },
    l4: { ...defaultLadder.l4, ...(providedLadder.l4 ?? {}) },
    archive: { ...defaultLadder.archive, ...(providedLadder.archive ?? {}) },
    diskCheck: { ...defaultLadder.diskCheck, ...(providedLadder.diskCheck ?? {}) },
  };
  if (!hasProvidedLadder) {
    retentionLadder.l3.keepDays = Math.max(retentionLadder.l3.keepDays, retentionLadder.l2.keepDays);
    if (retentionLadder.l4.keepDays !== 0) {
      retentionLadder.l4.keepDays = Math.max(retentionLadder.l4.keepDays, retentionLadder.l3.keepDays);
    }
  }

  const otel = {
    ...fallback.otel,
    ...(settings.otel ?? {}),
    resourceAttributes: {
      ...fallback.otel.resourceAttributes,
      ...(settings.otel?.resourceAttributes ?? {}),
    },
    disabledMetrics: Array.isArray(settings.otel?.disabledMetrics)
      ? [...settings.otel.disabledMetrics]
      : [...fallback.otel.disabledMetrics],
  };
  const thermal = {
    ...fallback.thermal,
    ...(settings.thermal ?? {}),
    extraChips: Array.isArray(settings.thermal?.extraChips)
      ? [...settings.thermal.extraChips]
      : [...fallback.thermal.extraChips],
  };
  const filesystems = {
    ...fallback.filesystems,
    ...(settings.filesystems && typeof settings.filesystems === "object" ? settings.filesystems : {}),
    includeContainerMounts: Boolean(settings.filesystems?.includeContainerMounts),
    sampleChangeThresholdBytes: Number(
      settings.filesystems?.sampleChangeThresholdBytes ?? fallback.filesystems.sampleChangeThresholdBytes,
    ),
    sampleHeartbeatMinutes: Number(
      settings.filesystems?.sampleHeartbeatMinutes ?? fallback.filesystems.sampleHeartbeatMinutes,
    ),
  };

  const alerts = {
    ...fallback.alerts,
    ...(settings.alerts && typeof settings.alerts === "object" ? settings.alerts : {}),
  };

  const interfaces = {
    ...fallback.interfaces,
    ...(settings.interfaces && typeof settings.interfaces === "object" ? settings.interfaces : {}),
  };

  const exportSettings = {
    ...fallback.export,
    ...(settings.export && typeof settings.export === "object" ? settings.export : {}),
  };

  return {
    ...fallback,
    ...settings,
    mode: typeof settings.mode === "string" && settings.mode.length > 0 ? settings.mode : fallback.mode,
    alerts,
    interfaces,
    export: exportSettings,
    targetDatabaseBytes: Number(settings.targetDatabaseBytes ?? fallback.targetDatabaseBytes),
    retentionHours: hasProvidedLadder
      ? retentionLadder.l1.keepDays * 24
      : Number(settings.retentionHours ?? fallback.retentionHours),
    rollupRetentionDays: hasProvidedLadder
      ? retentionLadder.l2.keepDays
      : Number(settings.rollupRetentionDays ?? fallback.rollupRetentionDays),
    retentionLadder,
    otel,
    thermal,
    filesystems,
    thresholds: normalizeThresholds(settings.thresholds),
    enabledSections: {
      ...fallback.enabledSections,
      ...(settings.enabledSections ?? {}),
    },
  };
}

function settingsFormControls() {
  return [
    elements.thresholdPreset,
    elements.daemonDefaultTheme,
    elements.daemonDefaultLayout,
    elements.daemonDefaultGraph,
    elements.daemonDefaultWindow,
    elements.daemonPollInterval,
    elements.daemonRetentionHours,
    elements.daemonRollupRetentionDays,
    elements.daemonL1KeepDays,
    elements.daemonL2KeepDays,
    elements.daemonL3Enabled,
    elements.daemonL3KeepDays,
    elements.daemonL4Enabled,
    elements.daemonL4KeepDays,
    elements.daemonL4Forever,
    elements.daemonDetailIntervalSec,
    elements.daemonFsChangeThresholdMib,
    elements.daemonFsHeartbeatMinutes,
    elements.daemonProcessFastKeepHours,
    elements.daemonArchiveQueryable,
    elements.daemonArchiveCold,
    elements.daemonArchiveColdAfterMonths,
    elements.daemonArchiveDirectory,
    elements.daemonDiskCheckIntervalMinutes,
    elements.daemonDiskCheckMinFreeGib,
    elements.daemonOtelEnabled,
    elements.daemonOtelEndpoint,
    elements.daemonOtelIntervalSec,
    elements.daemonOtelHeadersEnvVar,
    elements.daemonOtelAllSensors,
    elements.daemonOtelServiceName,
    elements.daemonOtelResourceAttributes,
    elements.daemonThermalEnabled,
    elements.daemonThermalExtraChips,
    elements.daemonDriveNvme,
    elements.daemonDriveSata,
    elements.daemonFanEnabled,
    elements.daemonFanChips,
    elements.daemonAlertsEnabled,
    elements.daemonAlertsWebhookUrl,
    elements.daemonAlertsHeadersEnvVar,
    elements.daemonAlertsConsecutiveTicks,
    elements.daemonAlertsCooldownSec,
    elements.daemonAlertsNotifyRecovery,
    elements.daemonAlertsDisks,
    elements.daemonAlertsTemperature,
    elements.daemonMode,
    elements.daemonInterfacesMcpEnabled,
    elements.daemonInterfacesExternalApiEnabled,
    elements.daemonExportEnabled,
    elements.daemonExportDestination,
    elements.daemonExportFormat,
    elements.daemonExportCompression,
    elements.daemonExportIntervalSec,
    elements.daemonExportWindowSec,
    elements.daemonExportPrefix,
    elements.daemonExportLocalDir,
    elements.daemonExportS3Endpoint,
    elements.daemonExportS3Region,
    elements.daemonExportS3Bucket,
    elements.daemonExportS3AccessKeyEnv,
    elements.daemonExportS3SigningKeyEnv,
    elements.daemonExportS3PathStyle,
    elements.daemonExportAzureAccount,
    elements.daemonExportAzureContainer,
    elements.daemonExportAzureSasEnv,
    elements.daemonExportScpTarget,
    elements.daemonExportScpPort,
    elements.daemonExportScpIdentityFile,
    elements.daemonDbBudgetMib,
    elements.daemonTopProcessCount,
    elements.daemonIncludeContainerMounts,
    elements.daemonCpuWarn,
    elements.daemonCpuCritical,
    elements.daemonMemoryWarn,
    elements.daemonMemoryCritical,
    elements.daemonDiskWarn,
    elements.daemonDiskCritical,
    elements.daemonLoadWarn,
    elements.daemonLoadCritical,
    elements.daemonPressureWarn,
    elements.daemonPressureCritical,
    elements.daemonRedactionDefault,
    elements.daemonSectionStatus,
    elements.daemonSectionOverview,
    elements.daemonSectionGpu,
    elements.daemonSectionThermals,
    elements.daemonSectionHistory,
    elements.daemonSectionFilesystem,
    elements.daemonSectionPressure,
    elements.daemonSectionProcesses,
  ].filter(Boolean);
}

function syncPressed(buttons, dataKey, activeValue) {
  for (const button of buttons) {
    button.setAttribute("aria-pressed", String(button.dataset[dataKey] === activeValue));
  }
}

function setControlValue(control, value) {
  if (control) control.value = String(value);
}

function setCheckboxValue(control, checked) {
  if (control) control.checked = Boolean(checked);
}

function applyTheme(theme, { persist = true } = {}) {
  const nextTheme = THEMES.has(theme) ? theme : "midnight";
  state.theme = nextTheme;
  document.body.dataset.theme = nextTheme;
  syncPressed(elements.themeButtons, "themeOption", nextTheme);
  setControlValue(elements.browserThemeSetting, nextTheme);
  if (persist) storeValue(STORAGE_KEYS.theme, nextTheme);
  redrawCharts();
  if (isCockpitLayout(state.layout)) renderCockpit(state.lastSnapshot);
}

function applyLayout(layout, { persist = true } = {}) {
  const nextLayout = LAYOUT_SET.has(layout) ? layout : "standard";
  state.layout = nextLayout;
  if (isCockpitLayout(nextLayout)) state.lastCockpitLayout = nextLayout;
  document.body.dataset.layout = nextLayout;
  syncPressed(elements.layoutButtons, "layoutOption", nextLayout);
  setControlValue(elements.browserLayoutSetting, nextLayout);
  if (elements.cockpitRoot) setHidden(elements.cockpitRoot, !isCockpitLayout(nextLayout));
  if (persist) storeValue(STORAGE_KEYS.layout, nextLayout);
  syncCockpitCarouselTimer();
  if (isCockpitLayout(nextLayout)) {
    renderCockpit(state.lastSnapshot);
  } else {
    state.historyChartInstance?.resize();
    redrawCharts();
  }
}

function setAlertColumns(columns, { persist = true } = {}) {
  const str = ALERT_COLUMNS_SET.has(String(columns)) ? String(columns) : "3";
  state.alertColumns = Number(str);
  state.cockpitAlertPage = 0;
  state.cockpitAlertElapsedMs = 0;
  setControlValue(elements.browserAlertColumnsSetting, str);
  if (persist) storeValue(STORAGE_KEYS.alertColumns, str);
  if (isCockpitLayout(state.layout)) renderCockpit(state.lastSnapshot);
}

function setAlertSpeed(speed, { persist = true } = {}) {
  const next = ALERT_SPEED_SET.has(speed) ? speed : "priority";
  state.alertSpeed = next;
  state.cockpitAlertElapsedMs = 0;
  setControlValue(elements.browserAlertSpeedSetting, next);
  if (persist) storeValue(STORAGE_KEYS.alertSpeed, next);
  if (isCockpitLayout(state.layout)) renderCockpit(state.lastSnapshot);
}

function setThermalRollSec(seconds, { persist = true } = {}) {
  const str = ROLLING_INTERVAL_SET.has(String(seconds)) ? String(seconds) : "0";
  state.thermalRollSec = Number(str);
  state.cockpitThermalElapsedMs = 0;
  setControlValue(elements.browserThermalRollSetting, str);
  if (persist) storeValue(STORAGE_KEYS.thermalRollSec, str);
  if (isCockpitLayout(state.layout)) renderCockpit(state.lastSnapshot);
}

function setSecondaryRollSec(seconds, { persist = true } = {}) {
  const str = ROLLING_INTERVAL_SET.has(String(seconds)) ? String(seconds) : "0";
  state.secondaryRollSec = Number(str);
  state.cockpitSecondaryElapsedMs = 0;
  setControlValue(elements.browserSecondaryRollSetting, str);
  if (persist) storeValue(STORAGE_KEYS.secondaryRollSec, str);
  if (isCockpitLayout(state.layout)) renderCockpit(state.lastSnapshot);
}

function toggleFullscreen() {
  if (!document.fullscreenElement) {
    document.documentElement.requestFullscreen?.().catch(() => {});
  } else {
    document.exitFullscreen?.().catch(() => {});
  }
}

function setGraphMode(mode, { persist = true } = {}) {
  const nextMode = Object.hasOwn(GRAPH_MODES, mode) ? mode : "line";
  state.graphMode = nextMode;
  syncPressed(elements.graphButtons, "graphMode", nextMode);
  setControlValue(elements.browserGraphSetting, nextMode);
  if (persist) storeValue(STORAGE_KEYS.graphMode, nextMode);
  drawHistoryChart();
}

function clampPercent(value) {
  if (!Number.isFinite(value)) return 0;
  return Math.max(0, Math.min(100, value));
}

function formatPercent(value) {
  return `${clampPercent(value).toFixed(value % 1 === 0 ? 0 : 1)}%`;
}

function loadPercent(snapshot) {
  return clampPercent((snapshot.load.one / Math.max(1, snapshot.cpu.cores)) * 100);
}

function metricStatus(value, warn, critical) {
  if (value == null) return "unknown";
  const numericValue = Number(value);
  if (!Number.isFinite(numericValue)) return "unknown";
  if (numericValue >= critical) return "critical";
  if (numericValue >= warn) return "warning";
  return "healthy";
}

function statusRank(status) {
  if (status === "critical") return 3;
  if (status === "warning") return 2;
  if (status === "stale") return 1;
  return 0;
}

function statusLabel(status) {
  if (status === "critical") return "Critical";
  if (status === "warning") return "Warning";
  if (status === "stale") return "Stale";
  if (status === "unknown") return "Unknown";
  return "Healthy";
}

function formatDurationMs(ms) {
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ${seconds % 60}s`;
  const hours = Math.floor(minutes / 60);
  return `${hours}h ${minutes % 60}m`;
}

function formatBytes(bytes) {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value >= 10 || unit === 0 ? 0 : 1)} ${units[unit]}`;
}

function formatUptime(seconds) {
  const days = Math.floor(seconds / 86400);
  const hours = Math.floor((seconds % 86400) / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${minutes}m`;
  return `${minutes}m`;
}

function formatSampleTime(timestamp) {
  return new Date(timestamp).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

function formatSampleDateTime(timestamp) {
  return new Date(timestamp).toLocaleString([], {
    month: "short",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

function setText(node, value) {
  if (node) node.textContent = value;
}

function setHidden(node, hidden) {
  if (node) node.hidden = hidden;
}

function readStoredSettingsTab() {
  try {
    return window.localStorage.getItem(STORAGE_KEYS.settingsTab) ?? "general";
  } catch {
    return "general";
  }
}

function persistSettingsTab(tab) {
  try {
    window.localStorage.setItem(STORAGE_KEYS.settingsTab, tab);
  } catch {
    // A blocked storage API must not make settings navigation unusable.
  }
}

function selectSettingsTab(requested, { focus = false, persist = true, userInitiated = false } = {}) {
  if (userInitiated) state.pendingSettingsTab = null;
  const available = availableSettingsTabs(state.metricsAvailable, state.thermalAvailable);
  const selected = resolveSettingsTab(requested, available);
  state.activeSettingsTab = selected;
  for (const tab of elements.settingsTabs) {
    const active = tab.dataset.settingsTab === selected;
    tab.setAttribute("aria-selected", String(active));
    tab.tabIndex = active ? 0 : -1;
    if (active && focus) tab.focus();
  }
  for (const panel of elements.settingsPanels) {
    setHidden(panel, panel.dataset.settingsPanel !== selected);
  }
  if (persist) persistSettingsTab(selected);
  return selected;
}

function syncSettingsTabAvailability() {
  const available = availableSettingsTabs(state.metricsAvailable, state.thermalAvailable);
  for (const tab of elements.settingsTabs) {
    setHidden(tab, !available.includes(tab.dataset.settingsTab));
  }
  selectSettingsTab(state.pendingSettingsTab ?? state.activeSettingsTab, {
    persist: state.pendingSettingsTab === null,
  });
  syncSettingsSubTabs();
}

// ── Secondary (nested) tabs — ADR 0033 ──────────────────────────────────────
// A settings panel with more content than a short viewport can hold declares
// sub-groups and shows a second, quieter tablist. Three properties matter:
//
//   * The rows are separate keyboard scopes. Arrows move within the row that
//     holds focus and never jump to the other row.
//   * Selection is remembered PER PARENT tab, so returning to History lands
//     where it was left rather than on its first group.
//   * A sub-panel is HIDDEN, never unmounted. collectDaemonSettingsFromForm()
//     reads through the id-based `elements` cache, and a detached input still
//     answers `.value` — unmounting would keep saving, silently, with whatever
//     the field held when it left the document.
//
// Rows are queried live rather than cached at load, because the Metrics row is
// built at runtime from the daemon's registry and a load-time cache would
// always miss it.

function settingsSubTabsFor(parent) {
  return Array.from(document.querySelectorAll("[data-settings-subtab]")).filter(
    (tab) => tab.dataset.subtabParent === parent && !tab.hidden,
  );
}

function settingsSubPanelsFor(parent) {
  return Array.from(document.querySelectorAll("[data-settings-subpanel]")).filter(
    (panel) => panel.dataset.subtabParent === parent,
  );
}

function settingsSubTabParents() {
  const parents = new Set();
  for (const tab of document.querySelectorAll("[data-settings-subtab]")) {
    if (tab.dataset.subtabParent) parents.add(tab.dataset.subtabParent);
  }
  return Array.from(parents);
}

function readStoredSettingsSubTabs() {
  const stored = readStoredJson(STORAGE_KEYS.settingsSubTabs, null);
  // A hand-edited or stale key must not throw the dialog: anything that is not
  // a plain object is treated as "no memory yet".
  return stored && typeof stored === "object" && !Array.isArray(stored) ? stored : {};
}

function persistSettingsSubTab(parent, name) {
  storeJson(STORAGE_KEYS.settingsSubTabs, { ...readStoredSettingsSubTabs(), [parent]: name });
}

function selectSettingsSubTab(parent, requested, { focus = false, persist = true } = {}) {
  const tabs = settingsSubTabsFor(parent);
  const selected = resolveTabInRow(
    requested,
    tabs.map((tab) => tab.dataset.settingsSubtab),
  );
  if (selected === null) return null;
  for (const tab of tabs) {
    const active = tab.dataset.settingsSubtab === selected;
    tab.setAttribute("aria-selected", String(active));
    tab.tabIndex = active ? 0 : -1;
    if (active && focus) tab.focus();
  }
  for (const panel of settingsSubPanelsFor(parent)) {
    setHidden(panel, panel.dataset.settingsSubpanel !== selected);
  }
  state.activeSettingsSubTabs[parent] = selected;
  if (persist) persistSettingsSubTab(parent, selected);
  return selected;
}

function syncSettingsSubTabs() {
  const stored = readStoredSettingsSubTabs();
  for (const parent of settingsSubTabParents()) {
    // Persist nothing here: syncing is not a user choice, and writing on every
    // sync would overwrite a remembered row the user has not visited yet.
    selectSettingsSubTab(parent, state.activeSettingsSubTabs[parent] ?? stored[parent], {
      persist: false,
    });
  }
}

function toggleSettingsHelp(button) {
  const target = document.getElementById(button.getAttribute("aria-controls"));
  if (!target) return;
  const expanded = button.getAttribute("aria-expanded") === "true";
  button.setAttribute("aria-expanded", String(!expanded));
  setHidden(target, expanded);
}

function setDatasetStatus(node, status) {
  if (node) node.setAttribute("data-status", status);
}

function setGauge(node, value) {
  node?.style.setProperty("--value", String(clampPercent(value)));
}

function closeConfirmationDialog(accepted) {
  const resolver = state.activeConfirmation;
  state.activeConfirmation = null;

  if (elements.confirmationDialog?.open) {
    elements.confirmationDialog.close();
  } else {
    elements.confirmationDialog?.removeAttribute("open");
  }

  if (state.confirmationReturnFocus instanceof HTMLElement) {
    state.confirmationReturnFocus.focus();
  }
  state.confirmationReturnFocus = null;

  resolver?.(accepted);
}

function requestConfirmation({ title, message, confirmLabel = "Confirm", cancelLabel = "Cancel", tone = "default" }) {
  if (!elements.confirmationDialog) return Promise.resolve(false);

  if (state.activeConfirmation) closeConfirmationDialog(false);

  setText(elements.confirmationTitle, title);
  setText(elements.confirmationMessage, message);
  setText(elements.confirmationConfirmButton, confirmLabel);
  setText(elements.confirmationCancelButton, cancelLabel);
  elements.confirmationConfirmButton?.classList.toggle("danger", tone === "danger");
  state.confirmationReturnFocus = document.activeElement;

  return new Promise((resolve) => {
    state.activeConfirmation = resolve;
    if (typeof elements.confirmationDialog.showModal === "function") {
      elements.confirmationDialog.showModal();
    } else {
      elements.confirmationDialog.setAttribute("open", "");
    }
    elements.confirmationCancelButton?.focus();
  });
}

function closeSettingsTokenDialog(token) {
  const resolver = state.activeTokenRequest;
  state.activeTokenRequest = null;
  if (elements.settingsTokenInput) elements.settingsTokenInput.value = "";
  if (elements.settingsTokenDialog?.open) {
    elements.settingsTokenDialog.close();
  } else {
    elements.settingsTokenDialog?.removeAttribute("open");
  }
  resolver?.(token);
}

function requestSettingsToken({ rejected }) {
  if (!elements.settingsTokenDialog) return Promise.resolve("");
  if (state.activeTokenRequest) closeSettingsTokenDialog("");
  setHidden(elements.settingsTokenError, !rejected);
  return new Promise((resolve) => {
    state.activeTokenRequest = resolve;
    if (typeof elements.settingsTokenDialog.showModal === "function") {
      elements.settingsTokenDialog.showModal();
    } else {
      elements.settingsTokenDialog.setAttribute("open", "");
    }
    elements.settingsTokenInput?.focus();
  });
}

// Credentials belong only to this loaded page, never to a later program on
// the same origin. Remove only the credential cached by older dashboards.
let settingsToken = "";
const LEGACY_SETTINGS_TOKEN_KEY = "tinytop.settingsToken";
try {
  window.localStorage.removeItem(LEGACY_SETTINGS_TOKEN_KEY);
} catch {
  // Storage policy can deny even removal; never read the old value or include
  // the browser's error text, which can contain sensitive data, in the warning.
  console.warn("TinyTop could not remove an older saved settings token. Clear TinyTop's site data in this browser to remove it.");
}
const settingsFetch = createSettingsFetch({
  send: (url, init) => fetch(url, init),
  readToken: () => settingsToken,
  saveToken: (token) => {
    settingsToken = token;
  },
  askToken: requestSettingsToken,
});

function closeSettingsDialog() {
  resetPackwatch();
  settingsMore?.setAttribute("aria-expanded", "false");
  if (elements.settingsDialog?.open) {
    elements.settingsDialog.close();
  } else {
    elements.settingsDialog?.removeAttribute("open");
  }

  if (state.settingsReturnFocus instanceof HTMLElement) {
    state.settingsReturnFocus.focus();
  }
  state.settingsReturnFocus = null;
}

function openSettingsDialog() {
  if (!elements.settingsDialog) return;
  state.settingsReturnFocus = document.activeElement;
  state.pendingSettingsTab = readStoredSettingsTab();
  syncSettingsTabAvailability();
  if (typeof elements.settingsDialog.showModal === "function") {
    elements.settingsDialog.showModal();
  } else {
    elements.settingsDialog.setAttribute("open", "");
  }
  selectSettingsTab(state.activeSettingsTab, {
    focus: true,
    persist: state.pendingSettingsTab === null,
  });
  void fetchMetricRegistry();
  void refreshReleaseCheck();
  void loadAdvancedSettingsDocument();
}

function cssColor(name) {
  return getComputedStyle(document.body).getPropertyValue(name).trim();
}

function chartPalette() {
  return {
    cpu: cssColor("--chart-cpu") || "#22c55e",
    ram: cssColor("--chart-ram") || "#38bdf8",
    swap: cssColor("--chart-swap") || "#a78bfa",
    load: cssColor("--chart-load") || "#f59e0b",
    grid: cssColor("--border") || "#263244",
    text: cssColor("--text") || "#f8fafc",
    muted: cssColor("--muted") || "#94a3b8",
  };
}

function historySeries() {
  const palette = chartPalette();
  return [
    { key: "cpu", label: "CPU", values: state.history.cpu, color: palette.cpu, dashed: false },
    { key: "ram", label: "RAM", values: state.history.ram, color: palette.ram, dashed: false },
    { key: "swap", label: "SWAP", values: state.history.swap, color: palette.swap, dashed: false },
    { key: "load", label: "LOAD", values: state.history.load, color: palette.load, dashed: true },
  ];
}

function redrawCharts() {
  const palette = chartPalette();
  drawSparkline(elements.cpuSpark, state.history.cpu, palette.cpu);
  drawSparkline(elements.ramSpark, state.history.ram, palette.ram);
  drawSparkline(elements.swapSpark, state.history.swap, palette.swap);
  drawSparkline(elements.loadSpark, state.history.load, palette.load);
  drawTimelineRail();
  drawHistoryChart();
}

function snapshotCapturedAtMs(snapshot) {
  const parsed = Date.parse(snapshot.timestamp);
  return Number.isFinite(parsed) ? parsed : Date.now();
}

function snapshotMetricValues(snapshot) {
  return {
    cpu: snapshot.cpu.usagePercent,
    ram: snapshot.memory.usedPercent,
    swap: snapshot.swap.usedPercent,
    load: loadPercent(snapshot),
  };
}

function setHistoryValues(index, snapshot) {
  const values = snapshotMetricValues(snapshot);
  state.history.cpu[index] = values.cpu;
  state.history.ram[index] = values.ram;
  state.history.swap[index] = values.swap;
  state.history.load[index] = values.load;
}

function rebuildHistoryValues() {
  state.history.cpu = [];
  state.history.ram = [];
  state.history.swap = [];
  state.history.load = [];
  state.snapshots.forEach((sample, index) => {
    setHistoryValues(index, sample.snapshot);
  });
}

function resetHistory({ keepSelection = false } = {}) {
  state.snapshots = [];
  state.history.cpu = [];
  state.history.ram = [];
  state.history.swap = [];
  state.history.load = [];
  state.historyEmptyMessage = null;
  if (!keepSelection) state.selectedAtMs = null;
}

function trimHistory() {
  if (state.snapshots.length > MAX_HISTORY_RENDER_SAMPLES) {
    state.snapshots = state.snapshots.slice(-MAX_HISTORY_RENDER_SAMPLES);
    rebuildHistoryValues();
  }
}

function pushHistory(snapshot, capturedAtMs = snapshotCapturedAtMs(snapshot)) {
  const [entry] = normalizeHistorySamples([{ capturedAtMs, snapshot }], "raw");
  if (!entry) return;
  const existingIndex = state.snapshots.findIndex((sample) => sample.capturedAt === entry.capturedAt);

  if (existingIndex !== -1) {
    state.snapshots[existingIndex] = entry;
    state.snapshots.sort((left, right) => left.capturedAt - right.capturedAt);
    rebuildHistoryValues();
    return;
  }

  state.snapshots.push(entry);
  state.snapshots.sort((left, right) => left.capturedAt - right.capturedAt);
  rebuildHistoryValues();
  trimHistory();
}

function snapshotFromHistoryPoint(point) {
  const base = state.lastSnapshot ? structuredClone(state.lastSnapshot) : emptySnapshot(point.capturedAtMs);
  const capturedAt = Number(point.capturedAtMs) || Date.now();
  base.timestamp = new Date(capturedAt).toISOString();
  base.cpu.usagePercent = Number(point.cpuUsagePercent ?? 0);
  base.memory.usedPercent = Number(point.memoryUsedPercent ?? 0);
  base.swap.usedPercent = Number(point.swapUsedPercent ?? 0);
  base.load.one = (Number(point.loadPercent ?? 0) / 100) * Math.max(1, Number(base.cpu.cores ?? 1));
  base.processes = [];
  base.pressure = base.pressure ?? {};
  base.filesystems = Array.isArray(base.filesystems) ? base.filesystems : [];
  return base;
}

function emptySnapshot(capturedAtMs = Date.now()) {
  return {
    timestamp: new Date(capturedAtMs).toISOString(),
    identity: {
      hostname: "-",
      kernel: "-",
      distro: "-",
      uptimeSeconds: 0,
      runtime: { kind: "Unknown", confidence: "low", reason: "rollup point" },
    },
    cpu: { usagePercent: 0, cores: 1, times: { user: 0, nice: 0, system: 0, idle: 0, iowait: 0, irq: 0, softirq: 0, steal: 0 } },
    memory: { totalBytes: 0, usedBytes: 0, availableBytes: 0, usedPercent: 0 },
    swap: { totalBytes: 0, usedBytes: 0, usedPercent: 0 },
    load: { one: 0, five: 0, fifteen: 0, runnable: 0, totalThreads: 0, lastPid: 0 },
    pressure: {},
    filesystems: [],
    processes: [],
  };
}

function normalizedHistoryPoints(points, { source, resolutionMs } = {}) {
  if (!Array.isArray(points)) return [];
  const responseSource =
    typeof source === "string" ? source : Number.isFinite(Number(resolutionMs)) ? "rollup" : "raw";
  return points
    .filter((point) => Number.isFinite(Number(point?.capturedAtMs)))
    .map((point) => ({
      capturedAt: Number(point.capturedAtMs),
      snapshot: snapshotFromHistoryPoint(point),
      source: point.source ?? responseSource,
      resolutionMs: Number(point.resolutionMs ?? resolutionMs ?? 0),
      sampleCount: Number(point.sampleCount ?? 1),
    }))
    .sort((left, right) => left.capturedAt - right.capturedAt);
}

function downsampleHistorySamples(samples, maxSamples) {
  if (samples.length <= maxSamples) return samples;
  if (maxSamples <= 1) return samples.slice(-1);

  const selected = [];
  const seen = new Set();
  const step = (samples.length - 1) / (maxSamples - 1);

  for (let index = 0; index < maxSamples; index += 1) {
    const sample = samples[Math.round(index * step)];
    if (!sample || seen.has(sample.capturedAt)) continue;
    selected.push(sample);
    seen.add(sample.capturedAt);
  }

  return selected;
}

function hydrateHistory(samples, { keepSelection = false, source } = {}) {
  const selectedAtMs = state.selectedAtMs;
  resetHistory({ keepSelection });
  state.snapshots = downsampleHistorySamples(normalizeHistorySamples(samples, source), MAX_HISTORY_RENDER_SAMPLES);
  if (keepSelection) state.selectedAtMs = selectedAtMs;
  if (state.snapshots.length === 0) state.selectedAtMs = null;
  rebuildHistoryValues();

  renderSelectedSample();
  updateHistoryControls();
  redrawCharts();
}

function hydrateHistoryPoints(points, { keepSelection = false, source, resolutionMs, emptyMessage = null } = {}) {
  const selectedAtMs = state.selectedAtMs;
  resetHistory({ keepSelection });
  state.historyEmptyMessage = emptyMessage;
  state.snapshots = downsampleHistorySamples(
    normalizedHistoryPoints(points, { source, resolutionMs }),
    MAX_HISTORY_RENDER_SAMPLES,
  );
  if (keepSelection) state.selectedAtMs = selectedAtMs;
  if (state.snapshots.length === 0) state.selectedAtMs = null;
  rebuildHistoryValues();

  renderSelectedSample();
  updateHistoryControls();
  redrawCharts();
}

function drawSparkline(canvas, values, color) {
  if (!canvas) return;
  const context = canvas.getContext("2d");
  const palette = chartPalette();
  const ratio = window.devicePixelRatio || 1;
  const width = canvas.clientWidth || canvas.width;
  const height = canvas.clientHeight || canvas.height;
  canvas.width = Math.floor(width * ratio);
  canvas.height = Math.floor(height * ratio);
  context.scale(ratio, ratio);
  context.clearRect(0, 0, width, height);
  context.strokeStyle = palette.grid;
  context.globalAlpha = 0.45;
  context.lineWidth = 1;
  for (let line = 1; line < 3; line += 1) {
    const y = (height / 3) * line;
    context.beginPath();
    context.moveTo(0, y);
    context.lineTo(width, y);
    context.stroke();
  }
  context.globalAlpha = 1;
  if (values.length < 2) return;
  context.strokeStyle = color;
  context.lineWidth = 2;
  context.beginPath();
  const denominator = Math.max(1, values.length - 1);
  values.forEach((value, index) => {
    const x = (index / denominator) * width;
    const y = height - (clampPercent(value) / 100) * height;
    if (index === 0) context.moveTo(x, y);
    else context.lineTo(x, y);
  });
  context.stroke();
}

function drawTimelineRail() {
  const canvas = elements.timelineRail;
  if (!canvas) return;
  const context = canvas.getContext("2d");
  const palette = chartPalette();
  const ratio = window.devicePixelRatio || 1;
  const width = canvas.clientWidth || canvas.width;
  const height = canvas.clientHeight || canvas.height;
  canvas.width = Math.floor(width * ratio);
  canvas.height = Math.floor(height * ratio);
  context.scale(ratio, ratio);
  context.clearRect(0, 0, width, height);

  context.fillStyle = cssColor("--surface-2") || "#111827";
  context.fillRect(0, 0, width, height);
  context.strokeStyle = palette.grid;
  context.lineWidth = 1;
  context.strokeRect(0.5, 0.5, width - 1, height - 1);

  const samples = state.snapshots;
  if (samples.length < 2) {
    context.fillStyle = palette.muted;
    context.font = "700 12px system-ui, sans-serif";
    context.fillText(
      samples.length === 1 ? "One sample loaded" : state.historyEmptyMessage ?? "No history loaded",
      14,
      Math.round(height / 2),
    );
    return;
  }

  const first = samples[0].capturedAt;
  const latest = samples[samples.length - 1].capturedAt;
  const span = Math.max(1, latest - first);
  const thresholds = normalizeThresholds(state.daemonSettings.thresholds);
  const warnY = height - (clampPercent(thresholds.cpuWarn) / 100) * height;
  const criticalY = height - (clampPercent(thresholds.cpuCritical) / 100) * height;

  context.globalAlpha = 0.32;
  context.setLineDash([5, 4]);
  context.strokeStyle = cssColor("--amber") || "#f59e0b";
  context.beginPath();
  context.moveTo(0, warnY);
  context.lineTo(width, warnY);
  context.stroke();
  context.strokeStyle = cssColor("--red") || "#ef4444";
  context.beginPath();
  context.moveTo(0, criticalY);
  context.lineTo(width, criticalY);
  context.stroke();
  context.setLineDash([]);
  context.globalAlpha = 1;

  context.strokeStyle = palette.cpu;
  context.lineWidth = 2;
  context.beginPath();
  samples.forEach((sample, index) => {
    const x = ((sample.capturedAt - first) / span) * width;
    const y = height - (clampPercent(state.history.cpu[index] ?? 0) / 100) * (height - 16) - 8;
    if (index === 0) context.moveTo(x, y);
    else context.lineTo(x, y);
  });
  context.stroke();

  const range = visibleHistoryRange();
  const visibleFirst = samples[range.start]?.capturedAt ?? first;
  const visibleLatest = samples[Math.max(range.start, range.end - 1)]?.capturedAt ?? latest;
  const selectionX = ((visibleFirst - first) / span) * width;
  const selectionWidth = Math.max(6, ((visibleLatest - visibleFirst) / span) * width);
  context.fillStyle = "rgba(56, 189, 248, 0.12)";
  context.fillRect(selectionX, 0, selectionWidth, height);

  drawTimelineMarkers(context, first, span, width, height);

  const active = selectedSample() ?? samples[samples.length - 1];
  const markerX = ((active.capturedAt - first) / span) * width;
  context.strokeStyle = state.selectedAtMs === null ? cssColor("--green") || palette.cpu : palette.text;
  context.lineWidth = 2;
  context.beginPath();
  context.moveTo(markerX, 0);
  context.lineTo(markerX, height);
  context.stroke();
}

function drawTimelineMarkers(context, first, span, width, height) {
  if (!Array.isArray(state.historyMarkers) || state.historyMarkers.length === 0) return;
  const colors = {
    daemonStart: cssColor("--cyan") || "#38bdf8",
    settingsChange: cssColor("--violet") || "#a78bfa",
    coverageGap: cssColor("--amber") || "#f59e0b",
    diskPressure: cssColor("--red") || "#ef4444",
    diskRecovered: cssColor("--green") || "#22c55e",
  };
  context.save();
  context.lineWidth = 2;
  for (const marker of state.historyMarkers) {
    const occurredAt = Number(marker.occurredAtMs);
    if (!Number.isFinite(occurredAt)) continue;
    const x = ((occurredAt - first) / span) * width;
    if (x < 0 || x > width) continue;
    context.strokeStyle = colors[marker.markerType] ?? colors.coverageGap;
    context.globalAlpha = marker.markerType === "coverageGap" ? 0.75 : 0.95;
    context.beginPath();
    context.moveTo(x, 6);
    context.lineTo(x, height - 6);
    context.stroke();
  }
  context.restore();
}

function timelineTimestampFromPointer(event) {
  const canvas = elements.timelineRail;
  if (!canvas || state.snapshots.length === 0) return null;
  const rect = canvas.getBoundingClientRect();
  const x = Math.max(0, Math.min(rect.width, event.clientX - rect.left));
  const first = state.snapshots[0].capturedAt;
  const latest = state.snapshots[state.snapshots.length - 1].capturedAt;
  const percent = rect.width <= 0 ? 1 : x / rect.width;
  return first + (latest - first) * percent;
}

function handleTimelinePointer(event) {
  if (event.type === "pointermove" && !state.timelineDragging) return;
  if (event.type === "pointerdown") {
    state.timelineDragging = true;
    elements.timelineRail?.setPointerCapture?.(event.pointerId);
  }
  event.preventDefault();
  const timestamp = timelineTimestampFromPointer(event);
  if (timestamp !== null) selectHistoryTimestamp(timestamp);
}

function visibleHistoryRange() {
  const total = state.snapshots.length;
  if (total === 0) return { start: 0, end: 0, total, visible: 0 };

  const visible = Math.min(total, visibleHistoryCapacity());
  if (total <= visible) return { start: 0, end: total, total, visible };

  const liveStart = total - visible;
  const selectedIndex = inspectedIndex();
  if (selectedIndex === null) {
    return { start: liveStart, end: total, total, visible };
  }

  const centeredStart = selectedIndex - Math.floor(visible / 2);
  const start = Math.max(0, Math.min(centeredStart, liveStart));
  return { start, end: start + visible, total, visible };
}

function visibleHistoryCapacity() {
  if (state.graphMode !== "bar") return MAX_VISIBLE_HISTORY;
  const width = elements.historyChart?.clientWidth ?? 0;
  if (width <= 0) return MAX_VISIBLE_HISTORY;
  const plotWidth = Math.max(MIN_STACKED_BAR_WIDTH, width - BAR_CHART_SIDE_PADDING);
  const capacity = Math.floor(plotWidth / MIN_STACKED_BAR_WIDTH);
  return Math.max(MIN_VISIBLE_BAR_SAMPLES, Math.min(MAX_HISTORY_RENDER_SAMPLES, capacity));
}

function visibleHistorySeries(series, range) {
  return series
    .filter((item) => state.visibleSeries.has(item.key))
    .map((item) => ({
      ...item,
      values: item.values.slice(range.start, range.end),
    }));
}

function echartsApi() {
  return window.echarts;
}

function historyChartInstance() {
  const echarts = echartsApi();
  if (!elements.historyChart || !echarts) return null;
  if (!state.historyChartInstance) {
    state.historyChartInstance = echarts.init(elements.historyChart, null, { renderer: "canvas" });
    state.historyChartInstance.on("click", handleHistoryChartClick);
    state.historyChartInstance.getZr().on("click", handleHistoryPlotClick);
  }
  return state.historyChartInstance;
}

function historyChartColors(palette, series = historySeries()) {
  return series.map((item) => item.color ?? palette[item.key]).filter(Boolean);
}

function historyCategories(range) {
  return state.snapshots.slice(range.start, range.end).map((sample) => formatSampleTime(sample.capturedAt));
}

function baseCartesianOption(palette, range, series = historySeries()) {
  return {
    animation: false,
    color: historyChartColors(palette, series),
    backgroundColor: "transparent",
    grid: {
      top: 42,
      right: 18,
      bottom: 28,
      left: 52,
      containLabel: false,
    },
    legend: {
      top: 8,
      left: 8,
      itemWidth: 16,
      itemHeight: 3,
      textStyle: { color: palette.text },
      data: series.map((metric) => metric.label),
    },
    tooltip: {
      trigger: "axis",
      confine: true,
      valueFormatter: (value) => formatPercent(Number(value)),
      axisPointer: { type: state.graphMode === "bar" ? "shadow" : "line" },
    },
    xAxis: {
      type: "category",
      boundaryGap: state.graphMode === "bar",
      data: historyCategories(range),
      axisLine: { lineStyle: { color: palette.grid } },
      axisTick: { show: false },
      axisLabel: {
        color: palette.muted,
        hideOverlap: true,
        maxInterval: Math.max(1, Math.floor(Math.max(1, range.visible) / 6)),
      },
    },
    yAxis: {
      type: "value",
      min: 0,
      axisLabel: {
        color: palette.muted,
        formatter: "{value}%",
      },
      splitLine: { lineStyle: { color: palette.grid } },
    },
  };
}

function thresholdMarkers(item) {
  const thresholds = normalizeThresholds(state.daemonSettings.thresholds);
  const warningColor = cssColor("--amber") || "#f59e0b";
  const criticalColor = cssColor("--red") || "#ef4444";
  const values = {
    cpu: [thresholds.cpuWarn, thresholds.cpuCritical],
    ram: [thresholds.memoryWarn, thresholds.memoryCritical],
    swap: [thresholds.memoryWarn, thresholds.memoryCritical],
    load: [thresholds.loadWarn, thresholds.loadCritical],
  }[item.key];

  if (!values) return {};

  return {
    markLine: {
      silent: true,
      symbol: "none",
      data: [
        { yAxis: values[0], lineStyle: { color: warningColor, type: "dashed", opacity: 0.42 } },
        { yAxis: values[1], lineStyle: { color: criticalColor, type: "dashed", opacity: 0.5 } },
      ],
      label: { show: false },
    },
  };
}

function lineSeries(series) {
  return series.map((item) => ({
    name: item.label,
    type: "line",
    data: item.values.map(clampPercent),
    showSymbol: false,
    symbol: "circle",
    symbolSize: 5,
    smooth: false,
    lineStyle: {
      width: item.dashed ? 2 : 2.5,
      type: item.dashed ? "dashed" : "solid",
    },
    emphasis: { focus: "series" },
    ...thresholdMarkers(item),
  }));
}

function areaSeries(series) {
  return series.map((item) => ({
    name: item.label,
    type: "line",
    stack: "total",
    data: item.values.map(clampPercent),
    showSymbol: false,
    smooth: false,
    areaStyle: { opacity: item.label === "LOAD" ? 0.42 : 0.55 },
    lineStyle: { width: 1.8 },
    emphasis: { focus: "series" },
    ...thresholdMarkers(item),
  }));
}

function barSeries(series) {
  return series.map((item) => ({
    name: item.label,
    type: "bar",
    stack: "total",
    data: item.values.map(clampPercent),
    barMinWidth: MIN_STACKED_BAR_WIDTH,
    barMaxWidth: 28,
    emphasis: { focus: "series" },
  }));
}

function buildLineOption(palette, range, series) {
  const base = baseCartesianOption(palette, range, series);
  return {
    ...base,
    yAxis: {
      ...base.yAxis,
      max: 100,
    },
    series: lineSeries(series),
  };
}

function buildAreaOption(palette, range, series) {
  const base = baseCartesianOption(palette, range, series);
  return {
    ...base,
    tooltip: {
      ...base.tooltip,
      order: "seriesDesc",
    },
    series: areaSeries(series),
  };
}

function buildBarOption(palette, range, series) {
  return {
    ...baseCartesianOption(palette, range, series),
    series: barSeries(series),
  };
}

function buildHeatmapOption(palette, range, series) {
  const categories = historyCategories(range);
  const data = [];
  series.forEach((item, rowIndex) => {
    item.values.forEach((value, index) => {
      data.push([index, rowIndex, clampPercent(value)]);
    });
  });

  return {
    animation: false,
    backgroundColor: "transparent",
    grid: {
      top: 36,
      right: 18,
      bottom: 46,
      left: 54,
      containLabel: false,
    },
    tooltip: {
      position: "top",
      confine: true,
      formatter: (params) => {
        const [sampleIndex, metricIndex, value] = params.value;
        return `${series[metricIndex]?.label ?? "Metric"}<br>${categories[sampleIndex]}: ${formatPercent(value)}`;
      },
    },
    xAxis: {
      type: "category",
      data: categories,
      splitArea: { show: true },
      axisTick: { show: false },
      axisLine: { lineStyle: { color: palette.grid } },
      axisLabel: {
        color: palette.muted,
        hideOverlap: true,
        maxInterval: Math.max(1, Math.floor(Math.max(1, range.visible) / 6)),
      },
    },
    yAxis: {
      type: "category",
      data: series.map((item) => item.label),
      axisTick: { show: false },
      axisLine: { lineStyle: { color: palette.grid } },
      axisLabel: { color: palette.text },
    },
    visualMap: {
      min: 0,
      max: 100,
      calculable: false,
      orient: "horizontal",
      left: "center",
      bottom: 8,
      textStyle: { color: palette.muted },
      inRange: {
        color: ["#e0f2fe", "#38bdf8", "#22c55e", "#f59e0b", "#ef4444"],
      },
    },
    series: [
      {
        name: "Usage",
        type: "heatmap",
        data,
        label: { show: false },
        emphasis: {
          itemStyle: {
            shadowBlur: 8,
            shadowColor: "rgba(0, 0, 0, 0.22)",
          },
        },
      },
    ],
  };
}

function buildTreemapOption(palette) {
  const sample = selectedSample();
  const colors = historyChartColors(palette, historySeries());
  const data = sampleMetricValues(sample).map(([name, value], index) => ({
    name,
    value: Math.max(0.1, clampPercent(value)),
    itemStyle: { color: colors[index] },
    label: {
      formatter: `${name}\n${formatPercent(value)}`,
    },
  }));

  return {
    animation: false,
    backgroundColor: "transparent",
    tooltip: {
      confine: true,
      formatter: (params) => `${params.name}: ${formatPercent(Number(params.value))}`,
    },
    series: [
      {
        type: "treemap",
        roam: false,
        nodeClick: false,
        breadcrumb: { show: false },
        top: 16,
        bottom: 12,
        left: 12,
        right: 12,
        label: {
          show: true,
          color: palette.text,
          fontWeight: 800,
          fontSize: 13,
        },
        upperLabel: { show: false },
        itemStyle: {
          borderColor: palette.grid,
          borderWidth: 2,
          gapWidth: 4,
        },
        data,
      },
    ],
  };
}

function historyChartOption(palette, range, series) {
  if (state.graphMode === "area") return buildAreaOption(palette, range, series);
  if (state.graphMode === "bar") return buildBarOption(palette, range, series);
  if (state.graphMode === "heatmap") return buildHeatmapOption(palette, range, series);
  if (state.graphMode === "treemap") return buildTreemapOption(palette);
  return buildLineOption(palette, range, series);
}

function drawHistoryChart() {
  const chart = historyChartInstance();
  if (!chart) return;
  const palette = chartPalette();
  const range = visibleHistoryRange();
  const series = visibleHistorySeries(historySeries(), range);
  chart.setOption(historyChartOption(palette, range, series), true);
}

function nearestHistoryIndex(timestampMs) {
  if (state.snapshots.length === 0) return null;
  const target = Number(timestampMs);
  if (!Number.isFinite(target)) return state.snapshots.length - 1;

  let bestIndex = 0;
  let bestDistance = Math.abs(state.snapshots[0].capturedAt - target);
  for (let index = 1; index < state.snapshots.length; index += 1) {
    const distance = Math.abs(state.snapshots[index].capturedAt - target);
    if (distance < bestDistance) {
      bestIndex = index;
      bestDistance = distance;
    }
  }
  return bestIndex;
}

function inspectedIndex() {
  if (state.selectedAtMs === null) return null;
  return nearestHistoryIndex(state.selectedAtMs);
}

function activeHistoryIndex() {
  if (state.snapshots.length === 0) return null;
  return inspectedIndex() ?? state.snapshots.length - 1;
}

function selectedSample() {
  if (state.snapshots.length === 0) return null;
  const index = activeHistoryIndex();
  return index === null ? null : state.snapshots[index];
}

function sampleMetricValues(sample) {
  if (!sample) return [];
  const snapshot = sample.snapshot;
  return [
    ["CPU", snapshot.cpu.usagePercent],
    ["RAM", snapshot.memory.usedPercent],
    ["SWAP", snapshot.swap.usedPercent],
    ["LOAD", loadPercent(snapshot)],
  ];
}

function renderHistorySampleValues(sample) {
  if (!elements.historySampleValues) return;
  const metrics = sampleMetricValues(sample);
  elements.historySampleValues.replaceChildren(
    ...metrics.map(([name, value]) => {
      const item = document.createElement("span");
      item.className = "history-sample-value";
      const label = document.createElement("span");
      const strong = document.createElement("strong");
      label.textContent = name;
      strong.textContent = formatPercent(value);
      item.append(label, strong);
      return item;
    }),
  );
}

function historySampleCountText(sampleCount, range) {
  const base = `${sampleCount} ${sampleCount === 1 ? "sample" : "samples"}`;
  if (sampleCount > range.visible && range.visible > 0) return `${base} / ${range.visible} shown`;
  return base;
}

function updateHistoryChartTitle(sample) {
  if (!elements.historyChart) return;
  if (!sample) {
    elements.historyChart.title = state.historyEmptyMessage ?? "No history samples loaded";
    return;
  }
  const metrics = sampleMetricValues(sample)
    .map(([name, value]) => `${name} ${formatPercent(value)}`)
    .join(", ");
  elements.historyChart.title = `${formatSampleDateTime(sample.capturedAt)} - ${metrics}`;
}

function updateHistoryControls() {
  const sampleCount = state.snapshots.length;
  const lastIndex = Math.max(0, sampleCount - 1);
  const activeIndex = activeHistoryIndex() ?? lastIndex;
  const activeSample = selectedSample();
  const firstSample = state.snapshots[0];
  const latestSample = state.snapshots[lastIndex];
  const range = visibleHistoryRange();
  const isLive = state.selectedAtMs === null;
  const windowLabel = HISTORY_WINDOWS[state.historyWindowKey]?.label ?? "Live";
  const positionText =
    activeSample && isLive
      ? `${windowLabel} - ${formatSampleDateTime(activeSample.capturedAt)}`
      : activeSample
        ? `Viewing ${formatSampleDateTime(activeSample.capturedAt)}`
        : "Live";
  const ariaValueText =
    activeSample && isLive
      ? `${windowLabel}, latest sample ${formatSampleDateTime(activeSample.capturedAt)}`
      : activeSample
        ? `Sample ${activeIndex + 1} of ${sampleCount}, ${formatSampleDateTime(activeSample.capturedAt)}`
        : "Live";

  setText(elements.sampleCount, historySampleCountText(sampleCount, range));
  setText(elements.historyPositionLabel, positionText);
  setText(elements.historyStartLabel, firstSample ? formatSampleDateTime(firstSample.capturedAt) : "-");
  setText(
    elements.historyEndLabel,
    latestSample ? `${windowLabel} - ${formatSampleTime(latestSample.capturedAt)}` : windowLabel,
  );
  renderHistorySampleValues(activeSample);
  updateHistoryChartTitle(activeSample);

  if (elements.historyChart) {
    elements.historyChart.setAttribute("aria-valuemin", String(firstSample?.capturedAt ?? 0));
    elements.historyChart.setAttribute("aria-valuemax", String(latestSample?.capturedAt ?? 0));
    elements.historyChart.setAttribute("aria-valuenow", String(activeSample?.capturedAt ?? latestSample?.capturedAt ?? 0));
    elements.historyChart.setAttribute("aria-valuetext", ariaValueText);
  }

  if (elements.timelineRail) {
    elements.timelineRail.setAttribute("aria-valuemin", String(firstSample?.capturedAt ?? 0));
    elements.timelineRail.setAttribute("aria-valuemax", String(latestSample?.capturedAt ?? 0));
    elements.timelineRail.setAttribute("aria-valuenow", String(activeSample?.capturedAt ?? latestSample?.capturedAt ?? 0));
    elements.timelineRail.setAttribute("aria-valuetext", ariaValueText);
  }

  if (elements.liveButton) {
    elements.liveButton.disabled = isLive;
  }

  if (elements.clearSessionButton) {
    elements.clearSessionButton.disabled = sampleCount === 0;
  }

  drawTimelineRail();
}

function renderSelectedSample() {
  const sample = selectedSample();
  if (!sample) {
    updateHistoryControls();
    return;
  }
  if (sample.source !== "raw") {
    updateHistoryControls();
    return;
  }
  renderSnapshotDetails(sample.snapshot, sample.processCpuUnreliable === true);
  updateHistoryControls();
}

function selectHistoryTimestamp(timestampMs) {
  const index = nearestHistoryIndex(timestampMs);
  if (index === null) return;
  const lastIndex = state.snapshots.length - 1;
  if (index >= lastIndex) {
    returnToLiveHistory();
    return;
  }
  state.selectedAtMs = state.snapshots[index].capturedAt;
  renderSelectedSample();
  redrawCharts();
}

function returnToLiveHistory() {
  state.selectedAtMs = null;
  renderSelectedSample();
  redrawCharts();
}

function clearSessionHistory() {
  resetHistory();
  updateHistoryControls();
  redrawCharts();
}

function selectHistoryPosition(index) {
  if (state.snapshots.length === 0) return;
  const lastIndex = state.snapshots.length - 1;
  const nextIndex = Math.max(0, Math.min(index, lastIndex));
  if (nextIndex >= lastIndex) returnToLiveHistory();
  else selectHistoryTimestamp(state.snapshots[nextIndex].capturedAt);
}

function historySampleIndexFromChartParams(params) {
  const range = visibleHistoryRange();
  if (range.visible <= 0) return null;
  if (state.graphMode === "treemap") return activeHistoryIndex() ?? state.snapshots.length - 1;

  const rawIndex = Array.isArray(params.value) ? params.value[0] : params.dataIndex;
  const visibleIndex = Number(rawIndex);
  if (!Number.isFinite(visibleIndex)) return null;
  return Math.max(range.start, Math.min(range.start + visibleIndex, range.end - 1));
}

function handleHistoryChartClick(params) {
  const index = historySampleIndexFromChartParams(params);
  if (index === null) return;
  selectHistoryPosition(index);
}

function handleHistoryPlotClick(event) {
  const chart = state.historyChartInstance;
  if (!chart || state.graphMode === "treemap") return;

  const point = [event.offsetX, event.offsetY];
  if (!chart.containPixel({ gridIndex: 0 }, point)) return;

  const range = visibleHistoryRange();
  const visibleCount = range.end - range.start;
  if (visibleCount <= 0) return;

  const [rawIndex] = chart.convertFromPixel({ gridIndex: 0 }, point);
  const visibleIndex =
    state.graphMode === "bar" || state.graphMode === "heatmap"
      ? Math.floor(Number(rawIndex))
      : Math.round(Number(rawIndex));
  if (!Number.isFinite(visibleIndex)) return;

  selectHistoryPosition(Math.max(range.start, Math.min(range.start + visibleIndex, range.end - 1)));
}

function moveHistorySelection(delta) {
  if (state.snapshots.length === 0) return;
  const lastIndex = state.snapshots.length - 1;
  const currentIndex = activeHistoryIndex() ?? lastIndex;
  selectHistoryPosition(currentIndex + delta);
}

function pressureValue(snapshot, key) {
  const value = snapshot.pressure?.[key]?.some?.avg10;
  return Number.isFinite(value) ? value : null;
}

function rootFilesystem(filesystems) {
  return filesystems.find((fs) => fs.mount === "/") ?? filesystems[0] ?? null;
}

function filesystemStatus(fs) {
  const thresholds = normalizeThresholds(state.daemonSettings.thresholds);
  return metricStatus(fs?.usedPercent ?? 0, thresholds.diskWarn, thresholds.diskCritical);
}

function pressureStatus(value) {
  const thresholds = normalizeThresholds(state.daemonSettings.thresholds);
  return metricStatus(value, thresholds.pressureWarn, thresholds.pressureCritical);
}

function recentTrend(key, currentValue) {
  const values = state.history[key] ?? [];
  const recent = values.slice(-6).filter((value) => Number.isFinite(Number(value)));
  if (recent.length < 2) return { label: "new", delta: 0 };
  const first = Number(recent[0]);
  const latest = Number(currentValue ?? recent[recent.length - 1]);
  const delta = latest - first;
  if (Math.abs(delta) < 1) return { label: "flat", delta };
  return { label: delta > 0 ? "rising" : "falling", delta };
}

function thresholdText(candidate) {
  if (!candidate || candidate.warn === null || candidate.critical === null) return "-";
  return `warn ${formatPercent(candidate.warn)} / critical ${formatPercent(candidate.critical)}`;
}

function createBar(value, status) {
  const bar = document.createElement("div");
  bar.className = "bar";
  bar.dataset.status = status;
  bar.style.setProperty("--value", String(clampPercent(value)));
  bar.append(document.createElement("span"));
  return bar;
}

function createLabelValue(labelText, valueText) {
  const row = document.createElement("div");
  row.className = "bar-label";
  const label = document.createElement("span");
  const value = document.createElement("span");
  label.textContent = labelText;
  value.textContent = valueText;
  row.append(label, value);
  return row;
}

function renderRootFilesystem(fs) {
  const status = filesystemStatus(fs);
  setDatasetStatus(elements.rootFilesystemCard, status);
  setText(elements.rootFilesystemName, fs ? `${fs.mount} on ${fs.filesystem}` : "-");
  setText(elements.rootFilesystemUsage, fs ? formatPercent(fs.usedPercent) : "-");
  if (elements.rootFilesystemBar) {
    elements.rootFilesystemBar.dataset.status = status;
    elements.rootFilesystemBar.style.setProperty("--value", String(clampPercent(fs?.usedPercent ?? 0)));
  }
}

function filterFilesystems(filesystems) {
  return partitionFilesystems(filesystems, state.filesystemShowSystem);
}

function renderFilesystems(filesystems) {
  const { visible: allVisible, hiddenCount, totalCount } = filterFilesystems(filesystems);
  const limit = state.filesystemShowSystem ? 24 : 12;
  const visible = allVisible.slice(0, limit);
  setText(
    elements.filesystemShowSystemLabel,
    hiddenCount > 0 ? `Show system mounts (${hiddenCount})` : "Show system mounts",
  );
  setText(elements.filesystemCount, `${visible.length} / ${totalCount} mounts`);
  if (!elements.filesystemList) return;

  elements.filesystemList.replaceChildren(
    ...visible.map((fs) => {
      const item = document.createElement("div");
      const status = filesystemStatus(fs);
      item.className = "filesystem-item";
      item.dataset.status = status;

      const name = document.createElement("div");
      name.className = "fs-name";
      const mount = document.createElement("strong");
      mount.title = fs.mount;
      mount.textContent = fs.mount;
      const meta = document.createElement("span");
      meta.textContent = `${fs.filesystem} - ${fs.type} - ${formatBytes(fs.usedBytes)} / ${formatBytes(fs.sizeBytes)}`;
      name.append(mount, meta);

      const sparkline = buildFilesystemSparklineSeries(state.filesystemHistory, fs.mount);
      if (sparkline) {
        const trend = document.createElement("div");
        trend.className = "fs-trend";
        trend.dataset.direction = sparkline.direction;
        const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
        svg.setAttribute("class", "fs-sparkline");
        svg.setAttribute("viewBox", "0 0 96 20");
        svg.setAttribute("aria-hidden", "true");
        const line = document.createElementNS("http://www.w3.org/2000/svg", "polyline");
        line.setAttribute("points", sparkline.points);
        svg.append(line);
        const delta = document.createElement("span");
        delta.className = "fs-trend-delta";
        delta.textContent = sparkline.label;
        trend.append(svg, delta);
        name.append(trend);
      }

      const bars = document.createElement("div");
      bars.className = "bar-group";
      const capacity = document.createElement("div");
      capacity.append(createLabelValue("Capacity", formatPercent(fs.usedPercent)), createBar(fs.usedPercent, status));

      const inodeValue = fs.inodeUsedPercent ?? 0;
      const inodeStatus = fs.inodeUsedPercent === null ? "unknown" : filesystemStatus({ usedPercent: inodeValue });
      const inodes = document.createElement("div");
      inodes.append(
        createLabelValue("Inodes", fs.inodeUsedPercent === null ? "n/a" : formatPercent(inodeValue)),
        createBar(inodeValue, inodeStatus),
      );

      bars.append(capacity, inodes);
      item.append(name, bars);
      return item;
    }),
  );
}

function renderFilesystemFreshness(snapshot) {
  const description = describeFilesystemFreshness(snapshot, state.pollMs);
  setText(elements.filesystemCapturedAt, description ?? "");
  setHidden(elements.filesystemCapturedAt, description === null);
}

function renderPressure(snapshot) {
  const items = [
    ["CPU", pressureValue(snapshot, "cpu"), "Scheduler contention"],
    ["Memory", pressureValue(snapshot, "memory"), "Allocation stalls"],
    ["I/O", pressureValue(snapshot, "io"), "Storage wait"],
  ];
  if (!elements.pressureList) return;
  elements.pressureList.replaceChildren(
    ...items.map(([name, value, description]) => {
      const item = document.createElement("div");
      const status = pressureStatus(value);
      item.className = "pressure-item";
      item.dataset.status = status;

      const top = document.createElement("div");
      top.className = "pressure-top";
      const strong = document.createElement("strong");
      const amount = document.createElement("span");
      strong.textContent = name;
      const formattedValue = formatPressureValue(value);
      amount.textContent = formattedValue === "—" ? formattedValue : `${formattedValue} avg10`;
      top.append(strong, amount);

      const descriptionNode = document.createElement("span");
      descriptionNode.className = "label";
      descriptionNode.textContent = description;
      item.append(top, createBar(value * 5, status), descriptionNode);
      return item;
    }),
  );
}

function sortProcesses(processes, sort) {
  return sortProcessRows(processes, sort);
}

function filteredProcesses(processes) {
  const filter = state.processFilter.trim().toLowerCase();
  if (!filter) return processes;
  return processes.filter((process) => {
    return String(process.pid).includes(filter) || String(process.command).toLowerCase().includes(filter);
  });
}

function syncProcessSortButtons(sort = state.processSort) {
  for (const button of elements.processSortButtons) {
    const active = button.dataset.processSort === sort.key;
    const header = button.closest("th");
    if (active) header?.setAttribute("aria-sort", sort.direction === "asc" ? "ascending" : "descending");
    else header?.removeAttribute("aria-sort");
    button.setAttribute("aria-pressed", String(active));
    button.title = active ? `Sorted ${sort.direction}` : "Sort";
  }
}

function redactCommandText(command) {
  return String(command ?? "")
    .replace(/(--?(?:password|passwd|token|secret|key|api-key)=)([^\s]+)/gi, "$1[redacted]")
    .replace(/(--?(?:password|passwd|token|secret|key|api-key)\s+)([^\s]+)/gi, "$1[redacted]")
    .replace(/(Bearer\s+)([A-Za-z0-9._~+/-]+=*)/gi, "$1[redacted]");
}

function processTrendForPid(pid) {
  const targetPid = Number(pid);
  if (!Number.isFinite(targetPid)) return [];
  return state.snapshots
    .map((sample) => {
      const process = sample.snapshot.processes?.find((candidate) => Number(candidate.pid) === targetPid);
      return process
        ? {
            capturedAt: sample.capturedAt,
            cpu: sample.processCpuUnreliable ? null : Number(process.cpuPercent ?? 0),
            memory: Number(process.memoryPercent ?? 0),
          }
        : null;
    })
    .filter(Boolean);
}

function drawProcessTrend(points) {
  const canvas = elements.processDetailTrend;
  if (!canvas) return;
  const context = canvas.getContext("2d");
  const palette = chartPalette();
  const ratio = window.devicePixelRatio || 1;
  const width = canvas.clientWidth || canvas.width;
  const height = canvas.clientHeight || canvas.height;
  canvas.width = Math.floor(width * ratio);
  canvas.height = Math.floor(height * ratio);
  context.scale(ratio, ratio);
  context.clearRect(0, 0, width, height);
  context.strokeStyle = palette.grid;
  context.strokeRect(0.5, 0.5, width - 1, height - 1);
  if (!points || points.length < 2) {
    context.fillStyle = palette.muted;
    context.font = "700 12px system-ui, sans-serif";
    context.fillText("Trend unavailable", 12, Math.round(height / 2));
    return;
  }

  for (const [key, color] of [
    ["cpu", palette.cpu],
    ["memory", palette.ram],
  ]) {
    context.strokeStyle = color;
    context.lineWidth = 2;
    context.beginPath();
    points.forEach((point, index) => {
      if (point[key] == null) return;
      const x = (index / Math.max(1, points.length - 1)) * width;
      const y = height - (clampPercent(point[key]) / 100) * (height - 12) - 6;
      if (index === 0 || points[index - 1][key] == null) context.moveTo(x, y);
      else context.lineTo(x, y);
    });
    context.stroke();
  }
}

async function copyProcessCommand() {
  const command = elements.processDetailRedactedCommand?.textContent ?? "";
  try {
    await navigator.clipboard?.writeText(command);
    renderSettingsStatus("Process command copied.");
  } catch {
    renderSettingsStatus("Clipboard unavailable.");
  }
}

function renderProcessDetail(process) {
  if (!elements.processDetailDialog) return;
  state.activeProcess = process;
  setText(elements.processDetailTitle, `PID ${process.pid}`);
  setText(elements.processDetailCommand, process.command ?? "-");
  setText(elements.processDetailRedactedCommand, redactCommandText(process.command));
  setText(elements.processDetailPid, String(process.pid ?? "-"));
  setText(elements.processDetailParentPid, process.parentPid ? String(process.parentPid) : "-");
  setText(elements.processDetailStartedAt, process.startedAt ? formatSampleDateTime(Date.parse(process.startedAt)) : "-");
  setText(elements.processDetailCpu, state.processCpuUnreliable ? "Unreliable (before 0.15.1)" : `${Number(process.cpuPercent ?? 0).toFixed(1)}%`);
  setText(elements.processDetailMemory, `${Number(process.memoryPercent ?? 0).toFixed(1)}%`);
  setText(elements.processDetailRss, formatBytes(Number(process.rssBytes ?? 0)));
  setText(elements.processDetailSwap, formatSwapBytes(process.swapBytes));
  setText(elements.processDetailGpu, formatGpuPercent(process.gpuPercent));
  drawProcessTrend(processTrendForPid(process.pid));
  if (typeof elements.processDetailDialog.showModal === "function") {
    elements.processDetailDialog.showModal();
  } else {
    elements.processDetailDialog.setAttribute("open", "");
  }
}

function renderGpus(gpus) {
  const list = Array.isArray(gpus) ? gpus : [];
  if (!elements.gpuPanel) return;
  elements.gpuPanel.hidden = list.length === 0;
  elements.gpuPanel.dataset.hasGpu = String(list.length > 0);
  if (state.daemonSettings.enabledSections.overview === false || state.daemonSettings.enabledSections.gpu === false) {
    elements.gpuPanel.hidden = true;
  }
  setText(elements.gpuCount, `${list.length} ${list.length === 1 ? "adapter" : "adapters"}`);
  if (!elements.gpuAdapters) return;

  elements.gpuAdapters.replaceChildren(
    ...list.map((adapter) => {
      const description = describeGpuAdapter(adapter);
      const item = document.createElement("li");
      const name = document.createElement("strong");
      const meta = document.createElement("span");
      const metrics = document.createElement("div");
      const busy = document.createElement("span");
      const busyLabel = document.createElement("span");
      const busyValue = document.createElement("strong");
      const memory = document.createElement("span");
      const memoryLabel = document.createElement("span");
      const memoryValue = document.createElement("strong");

      item.className = "gpu-adapter";
      name.className = "gpu-name";
      name.title = adapter.id;
      name.textContent = description.name;
      meta.className = "gpu-meta";
      meta.textContent = description.meta;
      metrics.className = "gpu-metrics";
      busy.className = "gpu-busy";
      busyLabel.className = "label";
      busyLabel.textContent = "Busy";
      busyValue.textContent = description.busy;
      busy.append(busyLabel, busyValue);
      memory.className = "gpu-memory";
      memoryLabel.className = "label";
      memoryLabel.textContent = "Memory";
      memoryValue.textContent = description.memory;
      memory.append(memoryLabel, memoryValue);
      metrics.append(busy, memory);

      if (description.temperature) {
        const temperature = document.createElement("span");
        const temperatureLabel = document.createElement("span");
        const temperatureValue = document.createElement("strong");
        temperature.className = "gpu-temp";
        temperatureLabel.className = "label";
        temperatureLabel.textContent = "Temperature";
        temperatureValue.textContent = description.temperature;
        temperature.append(temperatureLabel, temperatureValue);
        metrics.append(temperature);
      }

      item.append(name, meta, metrics);
      return item;
    }),
  );
}

function buildFanCard(sensor) {
  const card = document.createElement("article");
  card.className = "thermal-card fan-card";
  const kind = document.createElement("span");
  kind.className = "thermal-chip-tag";
  const chipIndex = /-(\d+)-(?:fan|pwm)\d+$/u.exec(sensor.stableId ?? "");
  const chip = chipIndex ? `${sensor.chip} #${Number(chipIndex[1]) + 1}` : sensor.chip;
  kind.textContent = `${chip} · ${sensor.kind === "pwm" ? "PWM duty" : "Fan speed"}`;
  const value = document.createElement("strong");
  value.className = "fan-value";
  value.textContent = formatFanValue(sensor);
  const label = document.createElement("span");
  label.className = "thermal-label";
  label.textContent = sensor.label || sensor.stableId;
  label.title = label.textContent;
  card.append(kind, value, label);
  return card;
}

function renderThermals(sensors, options) {
  const opts = options ?? {};
  const readings = Array.isArray(sensors) ? sensors : [];
  const list = readings.filter(isTemperatureSensor);
  const fans = readings.filter((sensor) => formatFanValue(sensor) !== null);
  if (!elements.thermalPanel) return;
  state.renderedSensors = readings;
  const count = list.length + fans.length;
  elements.thermalPanel.hidden = count === 0;
  elements.thermalPanel.dataset.hasThermal = String(count > 0);
  if (elements.fanReadings && elements.fanCards) {
    elements.fanReadings.hidden = fans.length === 0;
    elements.fanCards.replaceChildren(...fans.map(buildFanCard));
  }
  if (elements.driveCapture) {
    const driveTime = list.find((sensor) => Number.isFinite(sensor.capturedAtMs))?.capturedAtMs;
    elements.driveCapture.hidden = driveTime === undefined;
    elements.driveCapture.textContent = driveTime === undefined ? "" : `Drive temperatures sampled at ${new Date(driveTime).toLocaleTimeString()}`;
  }
  if (state.daemonSettings.enabledSections.overview === false || state.daemonSettings.enabledSections.thermals === false) {
    elements.thermalPanel.hidden = true;
  }
  setText(elements.thermalCount, `${count} ${count === 1 ? "sensor" : "sensors"}`);

  const validModes = new Set(["cards", "grouped", "trends", "arcs", "leds"]);
  const viewMode = validModes.has(state.thermalViewMode) ? state.thermalViewMode : "cards";
  const sortMode = state.thermalSortMode === "temp" ? "temp" : "headroom";
  const collapsed = Boolean(state.thermalCollapsed);
  const showAll = Boolean(state.thermalShowAll);
  const recordSample = opts.record !== false;

  // Track 60-second rolling sparkline history + session peak per sensor in browser memory.
  if (recordSample && list.length > 0) {
    const nowMs = Number.isFinite(opts.nowMs) ? opts.nowMs : Date.now();
    if (!state.thermalHistory) state.thermalHistory = new Map();
    if (!state.thermalSessionMax) state.thermalSessionMax = new Map();
    const maxPts = typeof THERMAL_HISTORY_MAX_POINTS === "number" ? THERMAL_HISTORY_MAX_POINTS : 40;
    for (const sensor of list) {
      if (!Number.isFinite(sensor?.value)) continue;
      const key = sensorIdentityKey(sensor);
      const prevMax = state.thermalSessionMax.get(key);
      if (prevMax === undefined || sensor.value > prevMax) {
        state.thermalSessionMax.set(key, sensor.value);
      }
      let series = state.thermalHistory.get(key);
      if (!series) {
        series = [];
        state.thermalHistory.set(key, series);
      }
      const last = series[series.length - 1];
      const atMs = Number.isFinite(sensor.capturedAtMs) ? sensor.capturedAtMs : nowMs;
      if (!last || atMs - last.atMs >= 250 || last.value !== sensor.value) {
        series.push({ atMs, value: sensor.value });
        if (series.length > maxPts) series.shift();
      }
    }
  }

  const summary = summarizeSensors(list);
  if (summary.leastHeadroom || summary.peak) {
    const parts = [];
    if (summary.leastHeadroom) {
      const lr = summary.leastHeadroom;
      const roomStr = lr.headroomC > 0 ? `${lr.headroomC.toFixed(0)}° left` : "over crit";
      parts.push(`Least headroom: ${lr.label} ${formatSensorValue(lr.value)} (${roomStr})`);
    }
    if (summary.peak && (!summary.leastHeadroom || summary.peak.label !== summary.leastHeadroom.label)) {
      parts.push(`Peak ${formatSensorValue(summary.peak.value)} (${summary.peak.label})`);
    }
    if (Number.isFinite(summary.average)) {
      parts.push(`Avg ${formatSensorValue(summary.average)}`);
    }
    if (summary.criticalCount > 0) {
      parts.push(`${summary.criticalCount} critical`);
    } else if (summary.hotCount > 0) {
      parts.push(`${summary.hotCount} hot`);
    }
    setText(elements.thermalSummary, parts.join(" · "));
  } else {
    setText(elements.thermalSummary, fans.length ? "Fan speed and PWM duty · read only" : "Live hardware temperatures, sorted by headroom.");
  }

  elements.thermalPanel.classList?.toggle("thermal-panel--collapsed", collapsed);
  if (elements.thermalBody) elements.thermalBody.hidden = collapsed;
  if (elements.thermalBarLegend) {
    elements.thermalBarLegend.hidden = collapsed || list.length === 0 || (viewMode !== "cards" && viewMode !== "grouped");
  }
  if (elements.thermalCollapseButton) {
    elements.thermalCollapseButton.setAttribute("aria-expanded", String(!collapsed));
    elements.thermalCollapseButton.textContent = collapsed ? "Expand" : "Collapse";
  }
  for (const button of elements.thermalModeButtons ?? []) {
    button.disabled = list.length === 0;
    button.setAttribute("aria-pressed", String(button.dataset?.thermalMode === viewMode));
  }
  for (const button of elements.thermalSortButtons ?? []) {
    button.disabled = list.length === 0;
    button.setAttribute("aria-pressed", String(button.dataset?.thermalSort === sortMode));
  }

  if (!elements.thermalGroups) return;
  if (list.length === 0 || collapsed) {
    if (elements.thermalExpandWrap) elements.thermalExpandWrap.hidden = true;
    if (list.length === 0) elements.thermalGroups.replaceChildren();
    return;
  }

  const SVG_NS = "http://www.w3.org/2000/svg";
  const makeSvg = (tag) =>
    typeof document.createElementNS === "function" ? document.createElementNS(SVG_NS, tag) : document.createElement(tag);

  const tierCssColor = (tier) => {
    switch (tier) {
      case "critical":
        return "var(--red)";
      case "hot":
        return "var(--amber)";
      case "warm":
        return "var(--cyan)";
      case "cool":
        return "var(--green)";
      default:
        return "var(--muted)";
    }
  };

  const buildSparkSvg = (sensor, samples, width, height, className) => {
    const svg = makeSvg("svg");
    svg.setAttribute("class", className);
    svg.setAttribute("viewBox", `0 0 ${width} ${height}`);
    svg.setAttribute("preserveAspectRatio", "none");
    svg.setAttribute("aria-hidden", "true");
    const tier = sensorHeadroomTier(sensor);
    const col = tierCssColor(tier);
    const limits = sensorEffectiveLimits(sensor);
    const warnPct = sensorScalePercent(limits.warn, sensor);
    const pointsSource =
      Array.isArray(samples) && samples.length >= 2
        ? samples.map((p) => p.value)
        : Number.isFinite(sensor.value)
          ? [sensor.value, sensor.value]
          : [];
    if (pointsSource.length >= 2) {
      const coords = pointsSource.map((v, idx) => {
        const x = (idx / (pointsSource.length - 1)) * width;
        const pct = sensorScalePercent(v, sensor) ?? 0;
        const y = height - (pct / 100) * (height - 4) - 2;
        return `${x.toFixed(1)},${y.toFixed(1)}`;
      });
      const area = makeSvg("polygon");
      area.setAttribute("points", `0,${height} ${coords.join(" ")} ${width},${height}`);
      area.setAttribute("fill", col);
      area.setAttribute("opacity", "0.14");
      svg.append(area);
      if (warnPct !== null) {
        const warnY = height - (warnPct / 100) * (height - 4) - 2;
        const line = makeSvg("line");
        line.setAttribute("x1", "0");
        line.setAttribute("x2", String(width));
        line.setAttribute("y1", warnY.toFixed(1));
        line.setAttribute("y2", warnY.toFixed(1));
        line.setAttribute("stroke", "var(--amber)");
        line.setAttribute("stroke-width", "1");
        line.setAttribute("stroke-dasharray", "3 3");
        line.setAttribute("opacity", "0.55");
        svg.append(line);
      }
      const poly = makeSvg("polyline");
      poly.setAttribute("points", coords.join(" "));
      poly.setAttribute("fill", "none");
      poly.setAttribute("stroke", col);
      poly.setAttribute("stroke-width", "1.6");
      poly.setAttribute("stroke-linejoin", "round");
      svg.append(poly);
    }
    return svg;
  };

  const formatRateNode = (samples) => {
    const span = document.createElement("span");
    const rate = sensorRatePerMin(samples);
    if (rate === null) {
      span.className = "thermal-rate";
      span.textContent = "—";
      return span;
    }
    const arrow = rate > 0.6 ? "↑" : rate < -0.6 ? "↓" : "→";
    span.className =
      rate > 0.6
        ? "thermal-rate thermal-rate--rising"
        : rate < -0.6
          ? "thermal-rate thermal-rate--cooling"
          : "thermal-rate";
    span.textContent = `${rate >= 0 ? "+" : ""}${rate.toFixed(1)}°/m ${arrow}`;
    return span;
  };

  const createSensorCard = (sensor) => {
    const severity = sensorSeverity(sensor.value, sensor.max, sensor.crit);
    const tier = sensorHeadroomTier(sensor);
    const tierLabel = sensorThermalTierLabel(tier);
    const severityLabel = severity === "warn" ? "warning" : severity;
    const valueText = formatSensorValue(sensor.value);
    const thresholdText = formatSensorThreshold(sensor.max, sensor.crit);
    const limits = sensorEffectiveLimits(sensor);
    const percent = sensorScalePercent(sensor.value, sensor);
    const warnPct = sensorScalePercent(limits.warn, sensor);
    const critPct = sensorScalePercent(limits.crit, sensor);
    const key = sensorIdentityKey(sensor);
    const sessionMax = state.thermalSessionMax?.get(key);
    const peakPct = Number.isFinite(sessionMax) ? sensorScalePercent(sessionMax, sensor) : null;
    const history = state.thermalHistory?.get(key) ?? [];
    const chipName = typeof sensor.chip === "string" && sensor.chip.length > 0 ? sensor.chip : "unknown";
    const room = sensorHeadroomC(sensor);
    const roomText = Number.isFinite(room) ? (room > 0 ? `${Math.round(room)}° left` : "over crit") : "";

    const card = document.createElement("article");
    const top = document.createElement("div");
    const badge = document.createElement("span");
    const value = document.createElement("strong");
    const label = document.createElement("div");
    const meta = document.createElement("div");
    const chipTag = document.createElement("span");
    const threshold = document.createElement("span");

    card.className = `thermal-card thermal-card--${tier} thermal-reading thermal-reading--${severity}`;
    card.dataset.severity = severity;
    card.dataset.tier = tier;
    card.setAttribute(
      "aria-label",
      `${chipName} ${sensor.label}: ${valueText}${thresholdText ? `; ${thresholdText}` : ""}; state ${severityLabel}`,
    );

    top.className = "thermal-card-top";
    badge.className = "thermal-tier-badge";
    badge.textContent = tierLabel;
    value.className = "thermal-value";
    value.textContent = valueText;
    top.append(badge, value);

    label.className = "thermal-label";
    label.textContent = sensor.label;
    label.title = `${chipName} · ${sensor.label} (warn ${Math.round(limits.warn)} °C · crit ${Math.round(limits.crit)} °C${Number.isFinite(sessionMax) ? ` · session peak ${formatSensorValue(sessionMax)}` : ""})`;

    meta.className = "thermal-card-meta";
    chipTag.className = "thermal-chip-tag";
    chipTag.textContent = classifySensorSubsystem(sensor);
    threshold.className = "thermal-threshold";
    threshold.textContent = thresholdText || roomText;
    meta.append(chipTag, threshold);

    card.append(top, label);

    if (percent !== null) {
      const bar = document.createElement("span");
      const fill = document.createElement("span");
      bar.className = "thermal-bar";
      bar.setAttribute("aria-hidden", "true");
      fill.className = `thermal-bar-fill thermal-bar-fill--${tier}`;
      fill.style.setProperty("width", `${percent}%`);
      bar.append(fill);
      if (warnPct !== null) {
        const tick = document.createElement("span");
        tick.className = "thermal-bar-tick thermal-bar-tick--warn";
        tick.style.setProperty("left", `${warnPct}%`);
        bar.append(tick);
      }
      if (critPct !== null) {
        const tick = document.createElement("span");
        tick.className = "thermal-bar-tick thermal-bar-tick--crit";
        tick.style.setProperty("left", `${critPct}%`);
        bar.append(tick);
      }
      if (peakPct !== null && Number.isFinite(sessionMax) && sessionMax > sensor.value + 0.1) {
        const tick = document.createElement("span");
        tick.className = "thermal-bar-tick thermal-bar-tick--peak";
        tick.style.setProperty("left", `${peakPct}%`);
        bar.append(tick);
      }
      card.append(bar);
    }

    if (history.length >= 2) {
      const sparkRow = document.createElement("div");
      sparkRow.className = "thermal-card-spark-row";
      sparkRow.append(buildSparkSvg(sensor, history, 112, 20, "thermal-mini-spark"), formatRateNode(history));
      card.append(sparkRow);
    }

    card.append(meta);
    return card;
  };

  const syncOverflow = (totalCount, limit) => {
    if (!elements.thermalExpandWrap || !elements.thermalExpandButton) return;
    const hasOverflow = totalCount > limit;
    elements.thermalExpandWrap.hidden = !hasOverflow;
    if (hasOverflow) {
      elements.thermalExpandButton.textContent = showAll
        ? `Show top ${limit}`
        : `Show all ${totalCount} sensors (${totalCount - limit} more)`;
    }
  };

  const limit = Number.isFinite(THERMAL_TOP_CARD_LIMIT) ? THERMAL_TOP_CARD_LIMIT : 12;
  const sorted = sortSensorsForView(list, sortMode);
  const visible = showAll || sorted.length <= limit ? sorted : sorted.slice(0, limit);

  if (viewMode === "grouped") {
    const groups = groupSensorsForDisplay(list);
    if (state.thermalExpandedGroups && !state.thermalExpandedInitialized) {
      state.thermalExpandedInitialized = true;
      groups.forEach((group, index) => {
        if (index === 0 || group.tier === "hot" || group.tier === "critical") {
          state.thermalExpandedGroups.add(group.key);
        }
      });
    }
    const container = document.createElement("div");
    container.className = "thermal-group-list";
    container.replaceChildren(
      ...groups.map((group) => {
        const expanded = state.thermalExpandedGroups ? state.thermalExpandedGroups.has(group.key) : true;
        const section = document.createElement("section");
        const toggle = document.createElement("button");
        const titleWrap = document.createElement("span");
        const chevron = document.createElement("span");
        const name = document.createElement("span");
        const count = document.createElement("span");
        const stats = document.createElement("span");
        const peak = document.createElement("span");
        const avg = document.createElement("span");
        const body = document.createElement("div");

        section.className = `thermal-group thermal-group--${group.tier}`;
        section.dataset.groupKey = group.key;
        section.dataset.tier = group.tier;

        toggle.type = "button";
        toggle.className = "thermal-group-toggle";
        toggle.dataset.thermalGroupToggle = group.key;
        toggle.setAttribute("aria-expanded", String(expanded));

        titleWrap.className = "thermal-group-title-wrap";
        chevron.className = "thermal-group-chevron";
        chevron.setAttribute("aria-hidden", "true");
        chevron.textContent = "▸";
        name.className = "thermal-group-name";
        name.textContent = group.name;
        count.className = "thermal-group-count";
        count.textContent = `${group.count} ${group.count === 1 ? "sensor" : "sensors"}`;
        titleWrap.append(chevron, name, count);

        stats.className = "thermal-group-stats";
        peak.className = "thermal-group-peak";
        peak.textContent = group.peak ? `Peak ${formatSensorValue(group.peak.value)}` : "—";
        avg.className = "thermal-group-avg";
        const roomSuffix =
          group.leastHeadroom && Number.isFinite(group.leastHeadroom.headroomC)
            ? ` · ${Math.round(group.leastHeadroom.headroomC)}° left`
            : "";
        avg.textContent = `${Number.isFinite(group.average) ? `Avg ${formatSensorValue(group.average)}` : ""}${roomSuffix}`;
        stats.append(peak, avg);

        toggle.append(titleWrap, stats);

        body.className = "thermal-group-body";
        body.hidden = !expanded;
        if (group.useCoreStrip) {
          const stripHeader = document.createElement("div");
          stripHeader.className = "thermal-core-strip-header";
          const leftNote = document.createElement("span");
          const limits = sensorEffectiveLimits(group.readings[0]);
          leftNote.textContent = `Core heatmap · warn ${Math.round(limits.warn)} °C · crit ${Math.round(limits.crit)} °C`;
          const finiteVals = group.readings.map((r) => r.value).filter(Number.isFinite);
          const rangeNote = document.createElement("span");
          rangeNote.textContent =
            finiteVals.length > 0
              ? `Range ${Math.min(...finiteVals).toFixed(0)}° – ${Math.max(...finiteVals).toFixed(0)}°`
              : "";
          stripHeader.append(leftNote, rangeNote);

          const strip = document.createElement("div");
          strip.className = "thermal-core-strip";
          const byLabel = [...group.readings].sort((a, b) =>
            String(a.label ?? "").localeCompare(String(b.label ?? ""), undefined, { numeric: true }),
          );
          strip.replaceChildren(
            ...byLabel.map((sensor, idx) => {
              const tier = sensorHeadroomTier(sensor);
              const cell = document.createElement("div");
              const cLabel = document.createElement("span");
              const cVal = document.createElement("strong");
              cell.className = `thermal-core-cell thermal-core-cell--${tier} thermal-reading`;
              cell.dataset.tier = tier;
              const sMax = state.thermalSessionMax?.get(sensorIdentityKey(sensor));
              cell.title = `${sensor.label}: ${formatSensorValue(sensor.value)}${Number.isFinite(sMax) ? ` (session peak ${formatSensorValue(sMax)})` : ""}`;
              cLabel.className = "thermal-core-cell-label";
              cLabel.textContent = shortCoreLabel(sensor.label, idx);
              cVal.className = "thermal-core-cell-value";
              cVal.textContent = Number.isFinite(sensor.value) ? `${Math.round(sensor.value)}°` : "—";
              cell.append(cLabel, cVal);
              return cell;
            }),
          );
          body.append(stripHeader, strip);
        } else {
          const grid = document.createElement("div");
          grid.className = "thermal-cards";
          grid.replaceChildren(...group.readings.map(createSensorCard));
          body.append(grid);
        }

        section.append(toggle, body);
        return section;
      }),
    );
    elements.thermalGroups.replaceChildren(container);
    if (elements.thermalExpandWrap) elements.thermalExpandWrap.hidden = true;
    return;
  }

  if (viewMode === "trends") {
    const rows = document.createElement("div");
    rows.className = "thermal-trends-list";
    rows.replaceChildren(
      ...visible.map((sensor) => {
        const tier = sensorHeadroomTier(sensor);
        const limits = sensorEffectiveLimits(sensor);
        const room = sensorHeadroomC(sensor);
        const history = state.thermalHistory?.get(sensorIdentityKey(sensor)) ?? [];
        const row = document.createElement("div");
        const ident = document.createElement("div");
        const name = document.createElement("div");
        const sub = document.createElement("div");
        const val = document.createElement("strong");
        const roomEl = document.createElement("span");

        row.className = `thermal-trend-row thermal-trend-row--${tier} thermal-reading`;
        row.dataset.tier = tier;
        ident.className = "thermal-trend-identity";
        name.className = "thermal-label";
        name.textContent = sensor.label;
        sub.className = "thermal-trend-sub";
        sub.textContent = `${classifySensorSubsystem(sensor)} · warn ${Math.round(limits.warn)}°`;
        ident.append(name, sub);

        val.className = "thermal-value";
        val.textContent = formatSensorValue(sensor.value);

        roomEl.className = "thermal-trend-room";
        roomEl.textContent = Number.isFinite(room) ? (room > 0 ? `${Math.round(room)}° left` : "over crit") : "—";

        row.append(
          ident,
          val,
          buildSparkSvg(sensor, history, 220, 28, "thermal-trend-spark"),
          formatRateNode(history),
          roomEl,
        );
        return row;
      }),
    );
    elements.thermalGroups.replaceChildren(rows);
    syncOverflow(sorted.length, limit);
    return;
  }

  if (viewMode === "arcs") {
    const grid = document.createElement("div");
    grid.className = "thermal-arcs-grid";
    grid.replaceChildren(
      ...visible.map((sensor) => {
        const tier = sensorHeadroomTier(sensor);
        const col = tierCssColor(tier);
        const limits = sensorEffectiveLimits(sensor);
        const pct = (sensorScalePercent(sensor.value, sensor) ?? 0) / 100;
        const warnPct = (sensorScalePercent(limits.warn, sensor) ?? 0.75) / 100;
        const room = sensorHeadroomC(sensor);
        const arcLen = 150.8;
        const dash = (pct * arcLen).toFixed(1);
        const warnAngle = (135 + warnPct * 270) * (Math.PI / 180);
        const wx = (40 + 32 * Math.cos(warnAngle)).toFixed(1);
        const wy = (40 + 32 * Math.sin(warnAngle)).toFixed(1);

        const card = document.createElement("article");
        const wrap = document.createElement("div");
        const svg = makeSvg("svg");
        const bgCircle = makeSvg("circle");
        const fgCircle = makeSvg("circle");
        const warnDot = makeSvg("circle");
        const center = document.createElement("div");
        const valEl = document.createElement("strong");
        const roomEl = document.createElement("small");
        const labelEl = document.createElement("div");
        const subEl = document.createElement("div");

        card.className = `thermal-arc-card thermal-arc-card--${tier} thermal-reading`;
        card.dataset.tier = tier;
        wrap.className = "thermal-arc-wrap";

        svg.setAttribute("width", "78");
        svg.setAttribute("height", "78");
        svg.setAttribute("viewBox", "0 0 80 80");
        svg.setAttribute("aria-hidden", "true");
        for (const [el, stroke, dashArray] of [
          [bgCircle, "var(--border)", "150.8 201.06"],
          [fgCircle, col, `${dash} 201.06`],
        ]) {
          el.setAttribute("cx", "40");
          el.setAttribute("cy", "40");
          el.setAttribute("r", "32");
          el.setAttribute("fill", "none");
          el.setAttribute("stroke", stroke);
          el.setAttribute("stroke-width", "6");
          el.setAttribute("stroke-linecap", "round");
          el.setAttribute("stroke-dasharray", dashArray);
          el.setAttribute("transform", "rotate(135 40 40)");
        }
        warnDot.setAttribute("cx", wx);
        warnDot.setAttribute("cy", wy);
        warnDot.setAttribute("r", "2.2");
        warnDot.setAttribute("fill", "var(--text)");
        svg.append(bgCircle, fgCircle, warnDot);

        center.className = "thermal-arc-center";
        valEl.textContent = Number.isFinite(sensor.value) ? `${Math.round(sensor.value)}°` : "—";
        roomEl.textContent = Number.isFinite(room) ? (room > 0 ? `${Math.round(room)}° left` : "CRIT") : "";
        center.append(valEl, roomEl);
        wrap.append(svg, center);

        labelEl.className = "thermal-arc-label";
        labelEl.textContent = sensor.label;
        labelEl.title = sensor.label;
        subEl.className = "thermal-arc-sub";
        subEl.textContent = classifySensorSubsystem(sensor);

        card.append(wrap, labelEl, subEl);
        return card;
      }),
    );
    elements.thermalGroups.replaceChildren(grid);
    syncOverflow(sorted.length, limit);
    return;
  }

  if (viewMode === "leds") {
    const wrapper = document.createElement("div");
    const rows = document.createElement("div");
    rows.className = "thermal-leds-list";
    rows.replaceChildren(
      ...visible.map((sensor) => {
        const tier = sensorHeadroomTier(sensor);
        const limits = sensorEffectiveLimits(sensor);
        const lit = Math.round(((sensorScalePercent(sensor.value, sensor) ?? 0) / 100) * 24);
        const warnIdx = Math.round(((sensorScalePercent(limits.warn, sensor) ?? 75) / 100) * 24);
        const critIdx = Math.round(((sensorScalePercent(limits.crit, sensor) ?? 90) / 100) * 24);
        const room = sensorHeadroomC(sensor);

        const row = document.createElement("div");
        const label = document.createElement("span");
        const track = document.createElement("div");
        const val = document.createElement("strong");
        const roomEl = document.createElement("span");

        row.className = `thermal-led-row thermal-led-row--${tier} thermal-reading`;
        row.dataset.tier = tier;
        label.className = "thermal-label";
        label.textContent = sensor.label;
        label.title = sensor.label;
        track.className = "thermal-led-track";
        track.setAttribute("aria-hidden", "true");
        for (let idx = 0; idx < 24; idx += 1) {
          const seg = document.createElement("span");
          seg.className = "thermal-led-seg";
          const zCol =
            idx >= critIdx
              ? "var(--red)"
              : idx >= warnIdx
                ? "var(--amber)"
                : idx >= Math.max(0, warnIdx - 3)
                  ? "var(--cyan)"
                  : "var(--green)";
          seg.style.setProperty(
            "background",
            idx < lit ? zCol : `color-mix(in srgb, ${zCol} 16%, var(--surface-3))`,
          );
          track.append(seg);
        }
        val.className = "thermal-value";
        val.textContent = formatSensorValue(sensor.value);
        roomEl.className = "thermal-trend-room";
        roomEl.textContent = Number.isFinite(room) ? (room > 0 ? `${Math.round(room)}° left` : "over crit") : "—";

        row.append(label, track, val, roomEl);
        return row;
      }),
    );
    wrapper.append(rows);

    const coreSensors = list.filter(isCoreLikeSensor);
    if (coreSensors.length >= 4) {
      const coresBox = document.createElement("div");
      coresBox.className = "thermal-led-cores";
      const header = document.createElement("div");
      header.className = "thermal-core-strip-header";
      const title = document.createElement("span");
      title.textContent = `CPU CORES (${coreSensors.length})`;
      const hottestCore = sortSensorsByTemperature(coreSensors)[0];
      const hotEl = document.createElement("span");
      hotEl.textContent = hottestCore ? `Hottest: ${hottestCore.label} ${formatSensorValue(hottestCore.value)}` : "";
      header.append(title, hotEl);

      const eq = document.createElement("div");
      eq.className = "thermal-led-eq";
      const orderedCores = [...coreSensors].sort((a, b) =>
        String(a.label ?? "").localeCompare(String(b.label ?? ""), undefined, { numeric: true }),
      );
      eq.replaceChildren(
        ...orderedCores.map((core, idx) => {
          const lit = Math.round(((sensorScalePercent(core.value, core) ?? 0) / 100) * 10);
          const col = document.createElement("div");
          const vbars = document.createElement("div");
          const lbl = document.createElement("span");
          col.className = "thermal-led-col";
          col.title = `${core.label}: ${formatSensorValue(core.value)}`;
          vbars.className = "thermal-led-vbars";
          for (let segIdx = 0; segIdx < 10; segIdx += 1) {
            const seg = document.createElement("span");
            seg.className = "thermal-led-vseg";
            const zCol =
              segIdx >= 8
                ? "var(--red)"
                : segIdx >= 6
                  ? "var(--amber)"
                  : segIdx >= 4
                    ? "var(--cyan)"
                    : "var(--green)";
            seg.style.setProperty(
              "background",
              segIdx < lit ? zCol : `color-mix(in srgb, ${zCol} 15%, var(--surface-3))`,
            );
            vbars.append(seg);
          }
          lbl.className = "thermal-core-cell-label";
          lbl.textContent = shortCoreLabel(core.label, idx);
          col.append(vbars, lbl);
          return col;
        }),
      );
      coresBox.append(header, eq);
      wrapper.append(coresBox);
    }

    elements.thermalGroups.replaceChildren(wrapper);
    syncOverflow(sorted.length, limit);
    return;
  }

  const grid = document.createElement("div");
  grid.className = "thermal-cards";
  grid.replaceChildren(...visible.map(createSensorCard));
  elements.thermalGroups.replaceChildren(grid);
  syncOverflow(sorted.length, limit);
}

// Shows which list is on screen and whether the other one exists for this
// sample. The pressed button is the list SHOWN, which differs from the stored
// choice only while a capture without a by-memory list is on screen.
function syncProcessView(shown) {
  for (const button of elements.processViewButtons) {
    const view = button.dataset.processView;
    button.setAttribute("aria-pressed", String(view === shown.view));
    if (view === "memory") {
      button.setAttribute("aria-disabled", String(!shown.memoryAvailable));
      button.setAttribute("aria-describedby", !shown.memoryAvailable && !shown.notice
        ? "process-memory-unavailable" : "process-view-notice");
    }
  }
  for (const button of elements.processGroupButtons) {
    button.setAttribute("aria-pressed", String(button.dataset.processGroup === state.processGroupMode));
  }
  if (elements.processTable) {
    elements.processTable.dataset.processView = shown.view;
    elements.processTable.dataset.processGroup = state.processGroupMode;
  }
  setText(elements.processViewDescription, PROCESS_VIEW_DESCRIPTIONS[shown.view]);
  // Keep unchanged live regions untouched on every poll.
  const warning = state.processCpuUnreliable
    ? "Process CPU values and ranking are unreliable in this capture from before the 0.15.1 fix."
    : null;
  for (const [node, message] of [[elements.processViewNotice, shown.notice], [elements.processCpuWarning, warning]]) {
    if (!node || (node.textContent === (message ?? "") && node.hidden === !message)) continue;
    node.hidden = !message;
    node.textContent = message ?? "";
  }
}

function renderProcesses(processes) {
  state.renderedProcesses = processes;
  const hasGpu = gpuColumnVisible(processes);
  if (elements.processTable) elements.processTable.dataset.hasGpu = String(hasGpu);
  const shown = processViewFor(processes, state.processView);
  const sort = displayedProcessSort(shown.view, state.processSort, hasGpu);
  const visible = filteredProcesses(sortProcesses(shown.rows, sort));
  setText(elements.processCount, processCounterText(visible.length, shown.rows.length));
  syncProcessView(shown);
  syncProcessSortButtons(sort);
  if (!elements.processRows) return;

  if (visible.length === 0) {
    const row = document.createElement("tr");
    const cell = document.createElement("td");
    cell.colSpan = hasGpu ? 8 : 7;
    cell.textContent = "No matching processes";
    row.append(cell);
    elements.processRows.replaceChildren(row);
    return;
  }

  const createProcessRow = (process, { child = false } = {}) => {
    const row = document.createElement("tr");
    if (child) row.className = "process-group-child-row";
    const pid = document.createElement("td");
    const command = document.createElement("td");
    const cpu = document.createElement("td");
    const memory = document.createElement("td");
    const rss = document.createElement("td");
    const swap = document.createElement("td");
    const gpu = document.createElement("td");
    const details = document.createElement("td");
    const detailButton = document.createElement("button");

    pid.textContent = String(process.pid);
    command.className = "command-cell";
    command.title = process.command;
    command.textContent = process.command;
    cpu.textContent = `${process.cpuPercent.toFixed(1)}%`;
    memory.textContent = `${process.memoryPercent.toFixed(1)}%`;
    rss.textContent = formatBytes(process.rssBytes);
    swap.textContent = formatSwapBytes(process.swapBytes);
    gpu.className = "gpu-cell";
    gpu.textContent = formatGpuPercent(process.gpuPercent);
    detailButton.className = "mini-button secondary";
    detailButton.type = "button";
    detailButton.textContent = "Open";
    detailButton.setAttribute("aria-label", `Open details for PID ${process.pid}`);
    detailButton.addEventListener("click", () => renderProcessDetail(process));
    details.append(detailButton);

    row.append(pid, command, cpu, memory, rss, swap, gpu, details);
    return row;
  };

  if (state.processGroupMode === "grouped") {
    const groups = groupProcessesByApp(visible, sort);
    setText(elements.processCount, `${groups.length} apps · ${visible.length} / ${shown.rows.length} rows`);
    const renderedRows = [];
    for (const group of groups) {
      const expanded = state.expandedProcessGroups.has(group.key);
      const groupRow = document.createElement("tr");
      groupRow.className = "process-group-row";
      const pidCell = document.createElement("td");
      const toggleButton = document.createElement("button");
      toggleButton.type = "button";
      toggleButton.className = "process-group-toggle";
      toggleButton.setAttribute("aria-expanded", String(expanded));
      toggleButton.setAttribute("aria-label", `${expanded ? "Collapse" : "Expand"} ${group.key} (${group.count} PIDs)`);
      toggleButton.textContent = `${expanded ? "▾" : "▸"} ${group.count}`;
      toggleButton.addEventListener("click", () => {
        if (state.expandedProcessGroups.has(group.key)) {
          state.expandedProcessGroups.delete(group.key);
        } else {
          state.expandedProcessGroups.add(group.key);
        }
        renderProcesses(state.renderedProcesses);
      });
      pidCell.append(toggleButton);

      const commandCell = document.createElement("td");
      commandCell.className = "command-cell";
      commandCell.title = `${group.key} (${group.count} ${group.count === 1 ? "process" : "processes"})`;
      const nameSpan = document.createElement("strong");
      nameSpan.textContent = group.key;
      const badgeSpan = document.createElement("span");
      badgeSpan.className = "process-group-badge";
      badgeSpan.textContent = `${group.count} ${group.count === 1 ? "PID" : "PIDs"}`;
      commandCell.append(nameSpan, badgeSpan);

      const cpuCell = document.createElement("td");
      cpuCell.textContent = `${group.cpuPercent.toFixed(1)}%`;
      const memCell = document.createElement("td");
      memCell.textContent = `${group.memoryPercent.toFixed(1)}%`;
      const rssCell = document.createElement("td");
      rssCell.textContent = formatBytes(group.rssBytes);
      const swapCell = document.createElement("td");
      swapCell.textContent = formatSwapBytes(group.swapBytes);
      const gpuCell = document.createElement("td");
      gpuCell.className = "gpu-cell";
      gpuCell.textContent = formatGpuPercent(group.gpuPercent);

      const detailsCell = document.createElement("td");
      const actionButton = document.createElement("button");
      actionButton.className = "mini-button secondary";
      actionButton.type = "button";
      if (group.count === 1) {
        actionButton.textContent = "Open";
        actionButton.setAttribute("aria-label", `Open details for PID ${group.processes[0].pid}`);
        actionButton.addEventListener("click", () => renderProcessDetail(group.processes[0]));
      } else {
        actionButton.textContent = expanded ? "Hide" : "PIDs";
        actionButton.setAttribute("aria-expanded", String(expanded));
        actionButton.setAttribute("aria-label", `${expanded ? "Hide" : "Show"} PIDs for ${group.key}`);
        actionButton.addEventListener("click", () => {
          if (state.expandedProcessGroups.has(group.key)) {
            state.expandedProcessGroups.delete(group.key);
          } else {
            state.expandedProcessGroups.add(group.key);
          }
          renderProcesses(state.renderedProcesses);
        });
      }
      detailsCell.append(actionButton);

      groupRow.append(pidCell, commandCell, cpuCell, memCell, rssCell, swapCell, gpuCell, detailsCell);
      renderedRows.push(groupRow);

      if (expanded) {
        for (const process of group.processes) {
          renderedRows.push(createProcessRow(process, { child: true }));
        }
      }
    }
    elements.processRows.replaceChildren(...renderedRows);
    return;
  }

  elements.processRows.replaceChildren(...visible.map((process) => createProcessRow(process)));
}

function applyMetricStatuses(snapshot) {
  const thresholds = normalizeThresholds(state.daemonSettings.thresholds);
  setDatasetStatus(elements.cpuPanel, metricStatus(snapshot.cpu.usagePercent, thresholds.cpuWarn, thresholds.cpuCritical));
  setDatasetStatus(elements.ramPanel, metricStatus(snapshot.memory.usedPercent, thresholds.memoryWarn, thresholds.memoryCritical));
  setDatasetStatus(elements.swapPanel, metricStatus(snapshot.swap.usedPercent, thresholds.memoryWarn, thresholds.memoryCritical));
  setDatasetStatus(elements.loadPanel, metricStatus(loadPercent(snapshot), thresholds.loadWarn, thresholds.loadCritical));
}

function computeSnapshotStatus(snapshot, nowMs = Date.now()) {
  if (!snapshot) {
    return {
      status: "stale",
      stateLabel: "Stale",
      summary: "Waiting for collector data",
      offender: "-",
      ageMs: 0,
      candidates: [],
      changedRecently: "No recent sample changes yet",
    };
  }

  const thresholds = normalizeThresholds(state.daemonSettings.thresholds);
  const loadCritical = thresholds.loadCritical;
  const pressureCritical = thresholds.pressureCritical;
  const ageMs = Math.max(0, nowMs - snapshotCapturedAtMs(snapshot));
  const staleAfterMs = Math.max(10_000, state.pollMs * 4);
  if (ageMs > staleAfterMs) {
    return {
      status: "stale",
      stateLabel: "Stale",
      summary: "Last collector sample is old",
      offender: "collector",
      ageMs,
      candidates: [],
      changedRecently: "Collector sample age crossed the stale threshold",
    };
  }

  const rootFs = rootFilesystem(snapshot.filesystems);
  const pressureMax = pressureMaximum([
    pressureValue(snapshot, "cpu"),
    pressureValue(snapshot, "memory"),
    pressureValue(snapshot, "io"),
  ]);
  const formattedPressure = formatPressureValue(pressureMax);
  const candidates = [
    {
      name: "CPU",
      key: "cpu",
      value: snapshot.cpu.usagePercent,
      formatted: formatPercent(snapshot.cpu.usagePercent),
      warn: thresholds.cpuWarn,
      critical: thresholds.cpuCritical,
      trend: recentTrend("cpu", snapshot.cpu.usagePercent),
      status: metricStatus(snapshot.cpu.usagePercent, thresholds.cpuWarn, thresholds.cpuCritical),
    },
    {
      name: "RAM",
      key: "ram",
      value: snapshot.memory.usedPercent,
      formatted: formatPercent(snapshot.memory.usedPercent),
      warn: thresholds.memoryWarn,
      critical: thresholds.memoryCritical,
      trend: recentTrend("ram", snapshot.memory.usedPercent),
      status: metricStatus(snapshot.memory.usedPercent, thresholds.memoryWarn, thresholds.memoryCritical),
    },
    {
      name: "Load",
      key: "load",
      value: loadPercent(snapshot),
      formatted: formatPercent(loadPercent(snapshot)),
      warn: thresholds.loadWarn,
      critical: thresholds.loadCritical,
      trend: recentTrend("load", loadPercent(snapshot)),
      status: metricStatus(loadPercent(snapshot), thresholds.loadWarn, loadCritical),
    },
    {
      name: "Disk",
      key: "disk",
      value: rootFs?.usedPercent ?? 0,
      formatted: rootFs ? formatPercent(rootFs.usedPercent) : "-",
      warn: thresholds.diskWarn,
      critical: thresholds.diskCritical,
      trend: { label: "current", delta: 0 },
      status: rootFs ? metricStatus(rootFs.usedPercent, thresholds.diskWarn, thresholds.diskCritical) : "unknown",
    },
    {
      name: "PSI",
      key: "pressure",
      value: pressureMax,
      formatted: formattedPressure === "—" ? formattedPressure : `${formattedPressure} avg10`,
      warn: thresholds.pressureWarn,
      critical: thresholds.pressureCritical,
      trend: { label: "current", delta: 0 },
      status: metricStatus(pressureMax, thresholds.pressureWarn, pressureCritical),
    },
  ];
  const worst = candidates.sort((left, right) => statusRank(right.status) - statusRank(left.status) || right.value - left.value)[0];
  const status = worst?.status === "unknown" ? "healthy" : (worst?.status ?? "healthy");
  const trend = worst?.trend;
  return {
    status,
    stateLabel: statusLabel(status),
    summary: status === "healthy" ? "All tracked thresholds are below warning" : `${worst.name} at ${worst.formatted}`,
    offender: status === "healthy" ? "-" : worst.name,
    ageMs,
    candidates,
    worst,
    changedRecently: trend ? `${worst.name} is ${trend.label} (${trend.delta >= 0 ? "+" : ""}${trend.delta.toFixed(1)} pts)` : "No recent trend",
  };
}

function renderOperatorStatus(snapshot, override) {
  const result = override ?? computeSnapshotStatus(snapshot);
  state.lastOperatorResult = result;
  setDatasetStatus(elements.operatorStatus, result.status);
  setText(elements.operatorState, result.stateLabel ?? statusLabel(result.status));
  setText(elements.operatorSummary, result.summary ?? "-");
  setText(elements.operatorOffender, result.offender ?? "-");
  setText(elements.operatorAge, formatDurationMs(result.ageMs ?? 0));
}

function renderOperatorDetail(result = state.lastOperatorResult) {
  if (!elements.operatorDetailBody) return;
  const rows = [];
  rows.push(["State", result?.stateLabel ?? statusLabel(result?.status)]);
  rows.push(["Sample age", formatDurationMs(result?.ageMs ?? 0)]);
  rows.push(["Worst offender", result?.offender ?? "-"]);
  rows.push(["What changed recently", result?.changedRecently ?? "No recent sample changes yet"]);

  const candidateRows = (result?.candidates ?? []).map((candidate) => {
    const row = document.createElement("div");
    row.className = "operator-detail-metric";
    row.dataset.status = candidate.status;
    const title = document.createElement("strong");
    const value = document.createElement("span");
    const threshold = document.createElement("span");
    const trend = document.createElement("span");
    title.textContent = candidate.name;
    value.textContent = candidate.formatted;
    threshold.textContent = thresholdText(candidate);
    trend.textContent = `trend ${candidate.trend?.label ?? "unknown"}`;
    row.append(title, value, threshold, trend);
    return row;
  });

  elements.operatorDetailBody.replaceChildren(
    ...rows.map(([labelText, valueText]) => {
      const row = document.createElement("div");
      row.className = "operator-detail-row";
      const label = document.createElement("span");
      const value = document.createElement("strong");
      label.textContent = labelText;
      value.textContent = valueText;
      row.append(label, value);
      return row;
    }),
    ...candidateRows,
  );
}

function openOperatorDetailDrawer() {
  if (!elements.operatorDetailDialog) return;
  renderOperatorDetail();
  state.operatorDetailReturnFocus = document.activeElement;
  if (typeof elements.operatorDetailDialog.showModal === "function") {
    elements.operatorDetailDialog.showModal();
  } else {
    elements.operatorDetailDialog.setAttribute("open", "");
  }
  elements.closeOperatorDetailButton?.focus();
}

function closeOperatorDetailDrawer() {
  if (elements.operatorDetailDialog?.open) elements.operatorDetailDialog.close();
  else elements.operatorDetailDialog?.removeAttribute("open");
  if (state.operatorDetailReturnFocus instanceof HTMLElement) state.operatorDetailReturnFocus.focus();
  state.operatorDetailReturnFocus = null;
}

function renderSnapshotDetails(snapshot, processCpuUnreliable = false) {
  const rootFs = rootFilesystem(snapshot.filesystems);
  const loadPressure = loadPercent(snapshot);
  const reason = snapshot.identity.runtime.reason || "Runtime detected";

  setText(elements.hostName, snapshot.identity.hostname);
  setText(elements.kernelName, snapshot.identity.kernel);
  setText(elements.distroName, snapshot.identity.distro);
  setText(elements.uptime, formatUptime(snapshot.identity.uptimeSeconds));
  setText(elements.runtimeSummary, formatRuntimeSummary(snapshot.identity.runtime));
  setText(elements.runtimeReason, reason);
  if (elements.runtimeReason) elements.runtimeReason.title = reason;
  setText(elements.runtimeKind, snapshot.identity.runtime.kind);
  setText(elements.runtimeConfidence, `${snapshot.identity.runtime.confidence} confidence`);
  renderRuntimeOriginNotice(state.versionMetadata, snapshot);

  setText(elements.cpuValue, formatPercent(snapshot.cpu.usagePercent));
  setText(elements.cpuCores, `${snapshot.cpu.cores} cores`);
  setGauge(elements.cpuGauge, snapshot.cpu.usagePercent);

  setText(elements.ramValue, formatPercent(snapshot.memory.usedPercent));
  setText(elements.ramTotal, formatBytes(snapshot.memory.totalBytes));
  setGauge(elements.ramGauge, snapshot.memory.usedPercent);

  setText(elements.swapValue, formatPercent(snapshot.swap.usedPercent));
  setText(elements.swapTotal, formatBytes(snapshot.swap.totalBytes));
  setGauge(elements.swapGauge, snapshot.swap.usedPercent);

  setText(elements.loadValue, formatPercent(loadPressure));
  setText(elements.loadCapacity, `${snapshot.load.one.toFixed(2)} / ${snapshot.cpu.cores} cores`);
  setGauge(elements.loadGauge, loadPressure);

  setText(elements.loadOne, snapshot.load.one.toFixed(2));
  setText(elements.loadContext, `${snapshot.load.five.toFixed(2)} / ${snapshot.load.fifteen.toFixed(2)} 5m/15m`);
  setText(elements.threadCount, formatCount(snapshot.load.totalThreads));
  setText(elements.runnableCount, `${formatCount(snapshot.load.runnable)} runnable`);
  setText(elements.rootUsed, rootFs ? formatPercent(rootFs.usedPercent) : "-");
  setText(elements.rootMount, rootFs ? `${rootFs.mount} on ${rootFs.filesystem}` : "-");

  const ioSummary = describeIoSummary(snapshot);
  setText(elements.diskIoValue, ioSummary.diskValue);
  setText(elements.diskIoDetail, ioSummary.diskDetail);
  if (elements.diskIoDetail) elements.diskIoDetail.title = ioSummary.diskDetail;
  setText(elements.networkIoValue, ioSummary.networkValue);
  setText(elements.networkIoDetail, ioSummary.networkDetail);
  if (elements.networkIoDetail) elements.networkIoDetail.title = ioSummary.networkDetail;

  applyMetricStatuses(snapshot);
  renderRootFilesystem(rootFs);
  renderFilesystems(snapshot.filesystems);
  renderFilesystemFreshness(snapshot);
  renderPressure(snapshot);
  renderGpus(snapshot.gpus);
  // Stored samples carry sensors too; only the newest live one feeds the
  // session peak and the rolling sparkline.
  renderThermals(displaySensors(snapshot), { record: snapshot.timestamp === state.lastSnapshot?.timestamp });
  state.processCpuUnreliable = processCpuUnreliable;
  renderProcesses(snapshot.processes);
}

function renderSnapshot(snapshot) {
  if (liveSampleEntersHistory(state.historyWindowKey)) pushHistory(snapshot);
  renderSelectedSample();
  if (liveSampleDrivesTiles(state.historyWindowKey, state.selectedAtMs)) {
    // A historical window is charted and nothing is scrubbed: the live sample
    // stays OUT of the charted series, but the tiles still report the machine
    // as it is now. This must run AFTER renderSelectedSample, which otherwise
    // leaves the tiles showing the window's last STORED sample -- on a raw-tier
    // window that is a real snapshot, so it silently froze the gauges.
    renderSnapshotDetails(snapshot);
  }
  redrawCharts();
  if (isCockpitLayout(state.layout)) renderCockpit(snapshot);
}

function formatRuntimeSummary(runtime) {
  if (!runtime?.kind || runtime.kind === "Unknown") return "Runtime";
  return runtime.kind;
}

function setLiveStatus(kind, label) {
  elements.liveDot.className = `status-dot ${kind}`;
  setText(elements.liveLabel, label);
}

function versionComponentLabel(metadata) {
  if (metadata.runtime === "rust") return "Rust collector/dashboard";
  if (metadata.component === "collector") return "Legacy Bun collector";
  return "Legacy Bun dashboard";
}

function detectClientRuntimeKind() {
  const platform = `${navigator.userAgentData?.platform ?? ""} ${navigator.platform ?? ""} ${navigator.userAgent ?? ""}`;
  if (/windows|win32|win64/i.test(platform)) return "Windows";
  if (/mac|darwin/i.test(platform)) return "macOS";
  if (/linux/i.test(platform)) return "Linux";
  return "Unknown";
}

function daemonRuntimeKind(metadata, snapshot) {
  if (metadata.daemon?.os === "windows") return "Windows";
  if (metadata.daemon?.os === "macos") return "macOS";
  if (snapshot.identity.runtime.kind === "WSL") return "WSL";
  if (metadata.daemon?.os === "linux") return "Linux";
  return snapshot.identity.runtime.kind ?? "Unknown";
}

function runtimeNoticeSqlite(metadata) {
  const path = metadata.daemon?.storage?.sqlitePath;
  return path ? ` SQLite: ${path}.` : "";
}

function renderRuntimeOriginNotice(metadata, snapshot) {
  const node = elements.runtimeOriginNotice;
  if (!node || !metadata || !snapshot) return;

  const clientKind = detectClientRuntimeKind();
  const servedKind = daemonRuntimeKind(metadata, snapshot);
  const sqlite = runtimeNoticeSqlite(metadata);
  let message = "";

  if (servedKind === "Windows") {
    message = `Native Windows TinyTop is serving this page on port ${metadata.daemon?.bind?.port ?? "?"}. If you meant the WSL/Linux daemon, open the WSL dashboard on port 4274.${sqlite}`;
  } else if (servedKind === "WSL") {
    message = `WSL/Linux TinyTop is serving this page on port ${metadata.daemon?.bind?.port ?? "?"}. Native Windows TinyTop defaults to port 4275.${sqlite}`;
  } else if (clientKind !== "Unknown" && servedKind !== "Unknown" && clientKind !== servedKind) {
    message = `Your browser looks like ${clientKind}, but this dashboard is served by ${servedKind}.${sqlite}`;
  }

  if (!message) {
    setHidden(node, true);
    setText(node, "");
    return;
  }

  node.dataset.runtime = servedKind.toLowerCase();
  setText(node, message);
  setHidden(node, false);
}

function renderVersion(metadata) {
  state.versionMetadata = metadata;
  const label = versionComponentLabel(metadata);
  const version = metadata.version ? `v${metadata.version}` : "version unknown";
  setText(elements.daemonVersion, `${label} ${version}`);
  if (elements.daemonVersion) {
    const sqlite = metadata.daemon?.storage?.sqlitePath;
    elements.daemonVersion.title = sqlite
      ? `Dashboard assets: ${metadata.dashboard}; SQLite: ${sqlite}`
      : metadata.dashboard ? `Dashboard assets: ${metadata.dashboard}` : label;
  }
  renderDaemonProcess(metadata);
  renderRuntimeOriginNotice(metadata, state.lastSnapshot);
}

// Which process is answering this page. Every value comes from /api/version,
// which already carried all of them except the pid. Rendered as text rather
// than left to a tooltip because "am I looking at the daemon I just restarted?"
// is a question you ask while something is already confusing. ADR 0035.
function renderDaemonProcess(metadata) {
  const daemon = metadata?.daemon;
  const bind = daemon?.bind;
  const runtime = [metadata?.runtime, daemon?.os, daemon?.arch].filter(Boolean).join(" · ");
  setText(elements.infoDaemonPid, daemon?.pid == null ? "not reported" : String(daemon.pid));
  setText(
    elements.infoDaemonBind,
    bind?.host && bind?.port != null ? `${bind.host}:${bind.port}` : "not reported",
  );
  setText(elements.infoDaemonRuntime, runtime.length > 0 ? runtime : "not reported");
  setText(elements.infoDaemonExecutable, daemon?.install?.executable ?? "not reported");
  setText(elements.infoDaemonDatabase, daemon?.storage?.sqlitePath ?? "not reported");
}

async function fetchVersion() {
  try {
    const response = await fetch(apiPath("/api/version"), { cache: "no-store" });
    if (!response.ok) throw new Error(`Version failed with HTTP ${response.status}`);
    const versionDoc = await response.json();
    renderVersion(versionDoc);
    renderInterfacesCliNote(versionDoc?.interfaces);
  } catch {
    setText(elements.daemonVersion, "Version unavailable");
    // Say so in Info too, rather than leaving the placeholder dashes there
    // looking like values the daemon reported.
    renderDaemonProcess(null);
  }
}

function renderSettingsStatus(message) {
  setText(elements.settingsStatus, message);
}

function renderSettingsDirtyIndicator() {
  setText(elements.cancelSettingsButton, state.settingsDirty ? "Discard daemon edits" : "Cancel");
  setHidden(elements.settingsDirtyIndicator, !state.settingsDirty);
}

function renderSettingsValidation(errors = state.settingsErrors, { outcome = false } = {}) {
  state.settingsErrors = outcome ? [] : errors;
  const hasContent = errors.length > 0;
  setHidden(elements.settingsValidationSummary, !hasContent);
  if (!elements.settingsValidationSummary) return;
  elements.settingsValidationSummary.dataset.status = outcome ? "valid" : "error";
  elements.settingsValidationSummary.textContent = hasContent ? errors.join(" ") : "";
}

function settingsThresholdPreset(settings) {
  const thresholds = normalizeThresholds(settings.thresholds);
  for (const [key, preset] of Object.entries(THRESHOLD_PRESETS)) {
    if (JSON.stringify(thresholds) === JSON.stringify(preset)) return key;
  }
  return "custom";
}

function validateRange(errors, label, value, min, max) {
  if (!Number.isFinite(value) || value < min || value > max) {
    errors.push(`${label} must be ${min}-${max}.`);
  }
}

function validateThresholdPair(errors, label, warn, critical) {
  if (warn > critical) {
    errors.push(`${label} warning must be less than or equal to critical.`);
  }
}

function validateDaemonSettings(settings = collectDaemonSettingsFromForm()) {
  // BEFORE any value is judged: can the controls even be read? A detached input
  // answers `.value` with a stale one, so every range check below would pass on
  // data the user is not looking at and the save would write it. Reported alone
  // rather than mixed in, because the remaining checks would be judging values
  // that did not come from the form. ADR 0034.
  const integrity = settingsIntegrityErrors(brokenSettingsControls(daemonSettingsControlManifest()));
  if (integrity.length > 0) {
    renderSettingsValidation(integrity);
    return integrity;
  }
  const errors = [];
  validateRange(errors, "Refresh ms", settings.pollIntervalMs, 250, 60_000);
  const intervalError = errors[0] ?? "";
  setText(elements.daemonPollError, intervalError);
  setHidden(elements.daemonPollError, !intervalError);
  if (intervalError) elements.daemonPollInterval.setAttribute("aria-invalid", "true");
  else elements.daemonPollInterval.removeAttribute("aria-invalid");
  validateRange(errors, "DB budget MiB", Math.round(settings.targetDatabaseBytes / 1024 / 1024), 1, 10_240);
  validateRange(errors, "Top processes per list", settings.topProcessCount, MIN_TOP_PROCESS_COUNT, MAX_TOP_PROCESS_COUNT);
  if (state.retentionLadderAvailable) {
    errors.push(
      ...validateRetentionLadder(
        settings.retentionLadder,
        state.settingsBaseline?.retentionLadder ?? null,
        state.historyCoverage?.disk ?? null,
      ),
      ...validateFilesystemSettings(settings.filesystems),
    );
  }
  if (state.otelAvailable) {
    errors.push(...state.otelResourceAttributeErrors, ...validateOtelSettings(settings.otel));
  }
  if (state.thermalAvailable) {
    errors.push(...validateThermalSettings(settings.thermal));
    if (settings.fans) errors.push(...validateFanSettings(settings.fans));
  }
  if (state.alertsAvailable) {
    errors.push(...validateAlertSettings(settings.alerts));
  }
  if (state.modeAvailable) {
    errors.push(...validateRuntimeMode(settings.mode));
  }
  if (state.exportAvailable) {
    errors.push(...validateExportSettings(settings.export));
  }
  for (const [label, warnKey, criticalKey] of [
    ["CPU", "cpuWarn", "cpuCritical"],
    ["RAM", "memoryWarn", "memoryCritical"],
    ["Disk", "diskWarn", "diskCritical"],
    ["Load", "loadWarn", "loadCritical"],
    ["Pressure", "pressureWarn", "pressureCritical"],
  ]) {
    validateRange(errors, `${label} warn`, settings.thresholds[warnKey], 0, 100);
    validateRange(errors, `${label} critical`, settings.thresholds[criticalKey], 0, 100);
    validateThresholdPair(errors, label, settings.thresholds[warnKey], settings.thresholds[criticalKey]);
  }
  renderSettingsValidation(errors);
  return errors;
}

function renderEffectiveSettings(settings = collectDaemonSettingsFromForm()) {
  if (!elements.effectiveSettingsReadout) return;
  const activeTheme = state.theme === settings.defaultTheme ? settings.defaultTheme : `${state.theme} over ${settings.defaultTheme}`;
  const activeLayout = state.layout === settings.defaultLayout ? settings.defaultLayout : `${state.layout} over ${settings.defaultLayout}`;
  const historyEntries = state.retentionLadderAvailable
    ? [
        ["L1", `${settings.retentionLadder.l1.keepDays} d`],
        ["L2", `${settings.retentionLadder.l2.keepDays} d`],
        ["L3", settings.retentionLadder.l3.enabled ? `${settings.retentionLadder.l3.keepDays} d` : "off"],
        [
          "L4",
          settings.retentionLadder.l4.enabled
            ? settings.retentionLadder.l4.keepDays === 0
              ? "forever"
              : `${settings.retentionLadder.l4.keepDays} d`
            : "off",
        ],
      ]
    : [
        ["History", `${settings.retentionHours} h`],
        ["Rollups", `${settings.rollupRetentionDays} d`],
      ];
  elements.effectiveSettingsReadout.replaceChildren(
    ...[
      ["Theme", activeTheme],
      ["Layout", activeLayout],
      ["Graph", state.graphMode],
      ["Window", state.historyWindowKey],
      ["Refresh", `${settings.pollIntervalMs} ms`],
      ...historyEntries,
      ["Budget", formatBytes(settings.targetDatabaseBytes)],
    ].map(([labelText, valueText]) => {
      const item = document.createElement("span");
      item.textContent = `${labelText}: ${valueText}`;
      return item;
    }),
  );
}

function markSettingsDirty() {
  state.settingsDirty = true;
  renderSettingsDirtyIndicator();
  const settings = collectDaemonSettingsFromForm();
  syncDerivedLegacyMirrors(settings);
  syncLadderControlStates();
  if (elements.thresholdPreset) elements.thresholdPreset.value = settingsThresholdPreset(settings);
  validateDaemonSettings(settings);
  renderEffectiveSettings(settings);
}

function applyThresholdPreset(presetKey) {
  const preset = THRESHOLD_PRESETS[presetKey];
  if (!preset) return;
  setControlValue(elements.daemonCpuWarn, preset.cpuWarn);
  setControlValue(elements.daemonCpuCritical, preset.cpuCritical);
  setControlValue(elements.daemonMemoryWarn, preset.memoryWarn);
  setControlValue(elements.daemonMemoryCritical, preset.memoryCritical);
  setControlValue(elements.daemonDiskWarn, preset.diskWarn);
  setControlValue(elements.daemonDiskCritical, preset.diskCritical);
  setControlValue(elements.daemonLoadWarn, preset.loadWarn);
  setControlValue(elements.daemonLoadCritical, preset.loadCritical);
  setControlValue(elements.daemonPressureWarn, preset.pressureWarn);
  setControlValue(elements.daemonPressureCritical, preset.pressureCritical);
  markSettingsDirty();
}

function resetSettingsForm() {
  populateDaemonSettings(state.settingsBaseline, { resetBaseline: false });
  state.settingsDirty = false;
  renderSettingsDirtyIndicator();
  renderSettingsStatus("Unsaved changes reset.");
}

function restoreDefaultSettings() {
  populateDaemonSettings({
    ...DEFAULT_DAEMON_SETTINGS,
    ...(state.settingsBaseline?.driveTemps && { driveTemps: { nvme: false, sata: false } }),
    ...(state.settingsBaseline?.fans && { fans: { enabled: false, chips: [] } }),
  }, { resetBaseline: false });
  state.settingsDirty = true;
  renderSettingsDirtyIndicator();
  renderSettingsStatus("Factory defaults staged.");
}

async function confirmSettingsDismissIfDirty() {
  if (!state.settingsDirty) {
    closeSettingsDialog();
    return;
  }
  const accepted = await requestConfirmation({
    title: "Discard settings changes?",
    message: "You have unsaved daemon settings changes in this dialog.",
    confirmLabel: "Discard",
    tone: "danger",
  });
  if (accepted) {
    resetSettingsForm();
    closeSettingsDialog();
  }
}

function applyEnabledSections(settings) {
  const enabledSections = {
    ...DEFAULT_DAEMON_SETTINGS.enabledSections,
    ...(settings.enabledSections ?? {}),
  };

  if (elements.operatorStatus) {
    setHidden(elements.operatorStatus, enabledSections.status === false);
  }

  for (const [section, nodes] of Object.entries(elements.sectionNodes)) {
    const enabled = Boolean(enabledSections[section]);
    for (const node of nodes) {
      const gpuUnavailable = node === elements.gpuPanel && (node.dataset.hasGpu !== "true" || enabledSections.gpu === false);
      const thermalUnavailable =
        node === elements.thermalPanel && (node.dataset.hasThermal !== "true" || enabledSections.thermals === false);
      setHidden(node, !enabled || gpuUnavailable || thermalUnavailable);
    }
  }

  for (const link of elements.sectionLinks) {
    const enabled = Boolean(enabledSections[link.dataset.sectionLink]);
    setHidden(link, !enabled);
  }

  if (isCockpitLayout(state.layout)) renderCockpit(state.lastSnapshot);
}

function populateDaemonSettings(settings, { resetBaseline = true } = {}) {
  const nextSettings = normalizeSettings(settings);
  state.daemonSettings = cloneSettings(nextSettings);
  state.pollMs = Math.max(250, Number(nextSettings.pollIntervalMs) || DEFAULT_POLL_MS);
  if (resetBaseline) {
    state.settingsBaseline = cloneSettings(nextSettings);
    state.settingsDirty = false;
  }

  setControlValue(elements.thresholdPreset, settingsThresholdPreset(nextSettings));
  setControlValue(elements.daemonDefaultTheme, nextSettings.defaultTheme);
  setControlValue(elements.daemonDefaultLayout, nextSettings.defaultLayout ?? "standard");
  setControlValue(elements.daemonDefaultGraph, nextSettings.defaultGraphMode);
  setControlValue(elements.daemonDefaultWindow, nextSettings.defaultHistoryWindow);
  setControlValue(elements.daemonPollInterval, nextSettings.pollIntervalMs);
  setControlValue(elements.daemonRetentionHours, nextSettings.retentionHours);
  setControlValue(elements.daemonRollupRetentionDays, nextSettings.rollupRetentionDays);
  if (state.otelAvailable) {
    setCheckboxValue(elements.daemonOtelEnabled, nextSettings.otel.enabled);
    setControlValue(elements.daemonOtelEndpoint, nextSettings.otel.endpoint);
    setControlValue(elements.daemonOtelIntervalSec, nextSettings.otel.intervalSec);
    setControlValue(elements.daemonOtelHeadersEnvVar, nextSettings.otel.headersEnvVar);
    setCheckboxValue(elements.daemonOtelAllSensors, nextSettings.otel.allSensors);
    setControlValue(elements.daemonOtelServiceName, nextSettings.otel.serviceName);
    setControlValue(elements.daemonOtelResourceAttributes, formatResourceAttributes(nextSettings.otel.resourceAttributes));
    state.otelResourceAttributeErrors = [];
  }
  if (state.thermalAvailable) {
    setCheckboxValue(elements.daemonDriveNvme, nextSettings.driveTemps?.nvme ?? false);
    setCheckboxValue(elements.daemonDriveSata, nextSettings.driveTemps?.sata ?? false);
    setCheckboxValue(elements.daemonFanEnabled, nextSettings.fans?.enabled ?? false);
    setControlValue(elements.daemonFanChips, formatThermalExtraChips(nextSettings.fans?.chips));
    setCheckboxValue(elements.daemonThermalEnabled, nextSettings.thermal.enabled);
    setControlValue(elements.daemonThermalExtraChips, formatThermalExtraChips(nextSettings.thermal.extraChips));
  }
  if (state.alertsAvailable) {
    setCheckboxValue(elements.daemonAlertsEnabled, nextSettings.alerts.enabled);
    setControlValue(elements.daemonAlertsWebhookUrl, nextSettings.alerts.webhookUrl);
    setControlValue(elements.daemonAlertsHeadersEnvVar, nextSettings.alerts.headersEnvVar);
    setControlValue(elements.daemonAlertsConsecutiveTicks, nextSettings.alerts.consecutiveTicks);
    setControlValue(elements.daemonAlertsCooldownSec, nextSettings.alerts.cooldownSec);
    setCheckboxValue(elements.daemonAlertsNotifyRecovery, nextSettings.alerts.notifyRecovery);
    setCheckboxValue(elements.daemonAlertsDisks, nextSettings.alerts.disks);
    setCheckboxValue(elements.daemonAlertsTemperature, nextSettings.alerts.temperature);
  }
  if (state.interfacesAvailable) {
    setCheckboxValue(elements.daemonInterfacesMcpEnabled, nextSettings.interfaces.mcpEnabled);
    setCheckboxValue(
      elements.daemonInterfacesExternalApiEnabled,
      nextSettings.interfaces.externalApiEnabled,
    );
  }
  if (state.modeAvailable) {
    setControlValue(elements.daemonMode, nextSettings.mode ?? "full");
  }
  if (state.exportAvailable) {
    const exp = nextSettings.export;
    setCheckboxValue(elements.daemonExportEnabled, exp.enabled);
    setControlValue(elements.daemonExportDestination, exp.destination);
    setControlValue(elements.daemonExportFormat, exp.format);
    setControlValue(elements.daemonExportCompression, exp.compression);
    setControlValue(elements.daemonExportIntervalSec, exp.intervalSec);
    setControlValue(elements.daemonExportWindowSec, exp.windowSec);
    setControlValue(elements.daemonExportPrefix, exp.prefix);
    setControlValue(elements.daemonExportLocalDir, exp.localDir);
    setControlValue(elements.daemonExportS3Endpoint, exp.s3Endpoint);
    setControlValue(elements.daemonExportS3Region, exp.s3Region);
    setControlValue(elements.daemonExportS3Bucket, exp.s3Bucket);
    setControlValue(elements.daemonExportS3AccessKeyEnv, exp.s3AccessKeyEnv);
    setControlValue(elements.daemonExportS3SigningKeyEnv, exp.s3SigningKeyEnv);
    setCheckboxValue(elements.daemonExportS3PathStyle, exp.s3PathStyle);
    setControlValue(elements.daemonExportAzureAccount, exp.azureAccount);
    setControlValue(elements.daemonExportAzureContainer, exp.azureContainer);
    setControlValue(elements.daemonExportAzureSasEnv, exp.azureSasEnv);
    setControlValue(elements.daemonExportScpTarget, exp.scpTarget);
    setControlValue(elements.daemonExportScpPort, exp.scpPort);
    setControlValue(elements.daemonExportScpIdentityFile, exp.scpIdentityFile);
    syncExportDestinationVisibility();
  }
  renderInterfacesCliNote(state.versionMetadata?.interfaces);
  if (state.retentionLadderAvailable) {
    setControlValue(elements.daemonL1KeepDays, nextSettings.retentionLadder.l1.keepDays);
    setControlValue(elements.daemonL2KeepDays, nextSettings.retentionLadder.l2.keepDays);
    setCheckboxValue(elements.daemonL3Enabled, nextSettings.retentionLadder.l3.enabled);
    setControlValue(elements.daemonL3KeepDays, nextSettings.retentionLadder.l3.keepDays);
    setCheckboxValue(elements.daemonL4Enabled, nextSettings.retentionLadder.l4.enabled);
    setControlValue(elements.daemonL4KeepDays, nextSettings.retentionLadder.l4.keepDays);
    setCheckboxValue(elements.daemonL4Forever, nextSettings.retentionLadder.l4.keepDays === 0);
    setControlValue(elements.daemonDetailIntervalSec, nextSettings.retentionLadder.detailIntervalSec);
    setControlValue(
      elements.daemonFsChangeThresholdMib,
      Math.round(nextSettings.filesystems.sampleChangeThresholdBytes / 1024 / 1024),
    );
    setControlValue(
      elements.daemonFsHeartbeatMinutes,
      nextSettings.filesystems.sampleHeartbeatMinutes,
    );
    setControlValue(elements.daemonProcessFastKeepHours, nextSettings.retentionLadder.processFastKeepHours);
    setCheckboxValue(elements.daemonArchiveQueryable, nextSettings.retentionLadder.archive.queryable);
    setCheckboxValue(elements.daemonArchiveCold, nextSettings.retentionLadder.archive.cold);
    setControlValue(elements.daemonArchiveColdAfterMonths, nextSettings.retentionLadder.archive.coldAfterMonths);
    setControlValue(elements.daemonArchiveDirectory, nextSettings.retentionLadder.archive.directory);
    setControlValue(elements.daemonDiskCheckIntervalMinutes, nextSettings.retentionLadder.diskCheck.intervalMinutes);
    setControlValue(
      elements.daemonDiskCheckMinFreeGib,
      nextSettings.retentionLadder.diskCheck.minFreeBytes / 1024 / 1024 / 1024,
    );
  }
  setControlValue(elements.daemonDbBudgetMib, Math.round(nextSettings.targetDatabaseBytes / 1024 / 1024));
  setControlValue(elements.daemonTopProcessCount, nextSettings.topProcessCount);
  setCheckboxValue(elements.daemonIncludeContainerMounts, nextSettings.filesystems.includeContainerMounts);
  setControlValue(elements.daemonCpuWarn, nextSettings.thresholds.cpuWarn);
  setControlValue(elements.daemonCpuCritical, nextSettings.thresholds.cpuCritical);
  setControlValue(elements.daemonMemoryWarn, nextSettings.thresholds.memoryWarn);
  setControlValue(elements.daemonMemoryCritical, nextSettings.thresholds.memoryCritical);
  setControlValue(elements.daemonDiskWarn, nextSettings.thresholds.diskWarn);
  setControlValue(elements.daemonDiskCritical, nextSettings.thresholds.diskCritical);
  setControlValue(elements.daemonLoadWarn, nextSettings.thresholds.loadWarn);
  setControlValue(elements.daemonLoadCritical, nextSettings.thresholds.loadCritical);
  setControlValue(elements.daemonPressureWarn, nextSettings.thresholds.pressureWarn);
  setControlValue(elements.daemonPressureCritical, nextSettings.thresholds.pressureCritical);
  setCheckboxValue(elements.daemonRedactionDefault, nextSettings.redactionDefault);
  setCheckboxValue(elements.daemonSectionStatus, nextSettings.enabledSections.status !== false);
  setCheckboxValue(elements.daemonSectionOverview, nextSettings.enabledSections.overview);
  setCheckboxValue(elements.daemonSectionGpu, nextSettings.enabledSections.gpu !== false);
  setCheckboxValue(elements.daemonSectionThermals, nextSettings.enabledSections.thermals !== false);
  setCheckboxValue(elements.daemonSectionHistory, nextSettings.enabledSections.history);
  setCheckboxValue(elements.daemonSectionFilesystem, nextSettings.enabledSections.filesystem);
  setCheckboxValue(elements.daemonSectionPressure, nextSettings.enabledSections.pressure);
  setCheckboxValue(elements.daemonSectionProcesses, nextSettings.enabledSections.processes);
  syncDerivedLegacyMirrors(nextSettings);
  syncRetentionLadderAvailability();
  syncLadderControlStates();
  validateDaemonSettings(nextSettings);
  renderEffectiveSettings(nextSettings);
  renderSettingsDirtyIndicator();
  applyEnabledSections(nextSettings);
  if (state.lastSnapshot) renderOperatorStatus(state.lastSnapshot);
}

// Every control collectDaemonSettingsFromForm() reads, paired with the label the
// user sees and gated by the capability that makes it readable at all — an
// absent runtime feature must not be reported as a broken form.
//
// This list has to stay in step with that function, so it is not trusted to:
// `tests/dashboard-settings-integrity.test.ts` extracts the `elements.*` set
// from BOTH and fails if they disagree. Drift is a red test, never a silent
// hole in the guard. ADR 0034.
function daemonSettingsControlManifest() {
  const entries = [
    ["Refresh ms", elements.daemonPollInterval],
    ["DB budget MiB", elements.daemonDbBudgetMib],
    ["Top processes per list", elements.daemonTopProcessCount],
    ["Include container mounts", elements.daemonIncludeContainerMounts],
    ["Default theme", elements.daemonDefaultTheme],
    ["Default layout", elements.daemonDefaultLayout],
    ["Default graph", elements.daemonDefaultGraph],
    ["Default window", elements.daemonDefaultWindow],
    ["Redact by default", elements.daemonRedactionDefault],
    ["Show status", elements.daemonSectionStatus],
    ["Show overview", elements.daemonSectionOverview],
    ["Show GPU", elements.daemonSectionGpu],
    ["Show thermals", elements.daemonSectionThermals],
    ["Show history", elements.daemonSectionHistory],
    ["Show filesystem", elements.daemonSectionFilesystem],
    ["Show pressure", elements.daemonSectionPressure],
    ["Show processes", elements.daemonSectionProcesses],
    ["CPU warn", elements.daemonCpuWarn],
    ["CPU critical", elements.daemonCpuCritical],
    ["RAM warn", elements.daemonMemoryWarn],
    ["RAM critical", elements.daemonMemoryCritical],
    ["Disk warn", elements.daemonDiskWarn],
    ["Disk critical", elements.daemonDiskCritical],
    ["Load warn", elements.daemonLoadWarn],
    ["Load critical", elements.daemonLoadCritical],
    ["Pressure warn", elements.daemonPressureWarn],
    ["Pressure critical", elements.daemonPressureCritical],
  ];
  if (state.retentionLadderAvailable) {
    entries.push(
      ["L1 raw days", elements.daemonL1KeepDays],
      ["L2 one-minute days", elements.daemonL2KeepDays],
      ["Enable L3", elements.daemonL3Enabled],
      ["L3 days", elements.daemonL3KeepDays],
      ["Enable L4", elements.daemonL4Enabled],
      ["L4 days", elements.daemonL4KeepDays],
      ["Keep L4 forever", elements.daemonL4Forever],
      ["Filesystem check seconds", elements.daemonDetailIntervalSec],
      ["FS change threshold MiB", elements.daemonFsChangeThresholdMib],
      ["FS heartbeat minutes", elements.daemonFsHeartbeatMinutes],
      ["Per-tick process history", elements.daemonProcessFastKeepHours],
      ["Queryable archive", elements.daemonArchiveQueryable],
      ["Cold CSV.gz archive", elements.daemonArchiveCold],
      ["Cold after months", elements.daemonArchiveColdAfterMonths],
      ["Archive directory", elements.daemonArchiveDirectory],
      ["Disk check minutes", elements.daemonDiskCheckIntervalMinutes],
      ["Minimum free GiB", elements.daemonDiskCheckMinFreeGib],
    );
  } else {
    // Read only on a runtime without a ladder; derived from L1/L2 otherwise.
    entries.push(
      ["History hours", elements.daemonRetentionHours],
      ["Rollup days", elements.daemonRollupRetentionDays],
    );
  }
  if (state.otelAvailable) {
    entries.push(
      ["Enable OpenTelemetry export", elements.daemonOtelEnabled],
      ["Endpoint", elements.daemonOtelEndpoint],
      ["Interval seconds", elements.daemonOtelIntervalSec],
      ["Headers environment variable", elements.daemonOtelHeadersEnvVar],
      ["Service name", elements.daemonOtelServiceName],
      ["Individual temperature channels", elements.daemonOtelAllSensors],
      ["Resource attributes", elements.daemonOtelResourceAttributes],
    );
    // The metric checkboxes are queried THROUGH this container, and
    // querySelectorAll works perfectly well on a detached subtree — so a
    // detached container yields a plausible, wrong disabled-metrics set.
    if (state.metricsAvailable) entries.push(["Metric selection", elements.metricsSettingsGroups]);
  }
  if (state.thermalAvailable) {
    entries.push(
      ["Collect CPU thermals", elements.daemonThermalEnabled],
      ["Additional hwmon chips", elements.daemonThermalExtraChips],
    );
    if (state.daemonSettings.driveTemps) {
      entries.push(["NVMe temperatures", elements.daemonDriveNvme], ["SATA temperatures", elements.daemonDriveSata]);
    }
    if (state.daemonSettings.fans) {
      entries.push(["Fan readings", elements.daemonFanEnabled], ["Fan chips", elements.daemonFanChips]);
    }
  }
  if (state.alertsAvailable) {
    entries.push(
      ["Send webhook alerts", elements.daemonAlertsEnabled],
      ["Webhook URL", elements.daemonAlertsWebhookUrl],
      ["Alert headers environment variable", elements.daemonAlertsHeadersEnvVar],
      ["Alert consecutive samples", elements.daemonAlertsConsecutiveTicks],
      ["Alert cooldown seconds", elements.daemonAlertsCooldownSec],
      ["Notify on recovery", elements.daemonAlertsNotifyRecovery],
      ["Alert on disks", elements.daemonAlertsDisks],
      ["Alert on temperatures", elements.daemonAlertsTemperature],
    );
  }
  if (state.interfacesAvailable) {
    entries.push(
      ["Enable MCP endpoint", elements.daemonInterfacesMcpEnabled],
      ["Enable External JSON API", elements.daemonInterfacesExternalApiEnabled],
    );
  }
  if (state.modeAvailable) {
    entries.push(["Runtime mode", elements.daemonMode]);
  }
  if (state.exportAvailable) {
    entries.push(
      ["Enable scheduled auto-export", elements.daemonExportEnabled],
      ["Export destination", elements.daemonExportDestination],
      ["Export format", elements.daemonExportFormat],
      ["Export compression", elements.daemonExportCompression],
      ["Export interval seconds", elements.daemonExportIntervalSec],
      ["Export window seconds", elements.daemonExportWindowSec],
      ["Export prefix", elements.daemonExportPrefix],
      ["Local export directory", elements.daemonExportLocalDir],
      ["S3 endpoint URL", elements.daemonExportS3Endpoint],
      ["S3 region", elements.daemonExportS3Region],
      ["S3 bucket", elements.daemonExportS3Bucket],
      ["S3 access key env var", elements.daemonExportS3AccessKeyEnv],
      ["S3 signing key env var", elements.daemonExportS3SigningKeyEnv],
      ["Use path-style S3 URLs", elements.daemonExportS3PathStyle],
      ["Azure storage account", elements.daemonExportAzureAccount],
      ["Azure container", elements.daemonExportAzureContainer],
      ["Azure SAS env var", elements.daemonExportAzureSasEnv],
      ["SCP target", elements.daemonExportScpTarget],
      ["SCP port", elements.daemonExportScpPort],
      ["SSH identity file", elements.daemonExportScpIdentityFile],
    );
  }
  return entries.map(([name, node]) => ({ name, node }));
}

function numberControlValue(control, fallback) {
  const value = Number(control?.value);
  return Number.isFinite(value) ? Math.round(value) : fallback;
}

function numericControlValue(control, fallback) {
  const value = Number(control?.value);
  return Number.isFinite(value) ? value : fallback;
}

function syncDerivedLegacyMirrors(settings) {
  if (!state.retentionLadderAvailable) return;
  setControlValue(elements.daemonRetentionHours, settings.retentionLadder.l1.keepDays * 24);
  setControlValue(elements.daemonRollupRetentionDays, settings.retentionLadder.l2.keepDays);
}

function syncLadderControlStates() {
  if (!state.retentionLadderAvailable) return;
  if (elements.daemonL3KeepDays) elements.daemonL3KeepDays.disabled = !elements.daemonL3Enabled?.checked;
  if (elements.daemonL4Forever) elements.daemonL4Forever.disabled = !elements.daemonL4Enabled?.checked;
  if (elements.daemonL4KeepDays) {
    elements.daemonL4KeepDays.disabled = !elements.daemonL4Enabled?.checked || Boolean(elements.daemonL4Forever?.checked);
  }
}

function syncRetentionLadderAvailability() {
  setHidden(elements.historyLadderSettingsGroup, !state.retentionLadderAvailable);
  setHidden(elements.historyLadderUnavailable, state.retentionLadderAvailable);
  setHidden(elements.exportSettingsButton, !state.retentionLadderAvailable);
  setHidden(elements.importSettingsButton, !state.retentionLadderAvailable);
  renderTierCoverage(state.historyCoverage?.tiers);
  if (elements.daemonRetentionHours) elements.daemonRetentionHours.readOnly = state.retentionLadderAvailable;
  if (elements.daemonRollupRetentionDays) elements.daemonRollupRetentionDays.readOnly = state.retentionLadderAvailable;
  setHidden(elements.daemonRetentionHoursDerived, !state.retentionLadderAvailable);
  setHidden(elements.daemonRollupRetentionDaysDerived, !state.retentionLadderAvailable);
  setHidden(elements.otelSettingsGroup, !state.otelAvailable);
  setHidden(elements.thermalSettingsGroup, !state.thermalAvailable);
  const isLinux = state.lastSnapshot?.identity?.platform === "linux";
  setHidden(elements.driveSettingsGroup, !isLinux || !state.thermalAvailable || !state.daemonSettings?.driveTemps);
  setHidden(elements.fanSettingsGroup, !isLinux || !state.thermalAvailable || !state.daemonSettings?.fans);
  setHidden(elements.webhookSettingsGroup, !state.alertsAvailable);
  setHidden(elements.interfacesSettingsGroup, !state.interfacesAvailable);
  setHidden(elements.exportSettingsGroup, !state.exportAvailable);
  if (elements.daemonMode?.parentElement) {
    setHidden(elements.daemonMode.parentElement, !state.modeAvailable);
  }
  setHidden(elements.advancedDocumentSettingsGroup, !state.settingsDocumentAvailable);
  setHidden(elements.advancedSettingsUnavailable, state.otelAvailable || state.exportAvailable || state.settingsDocumentAvailable);
  // Either half of Advanced can be absent, so its sub-tabs follow their groups.
  // Hidden BEFORE the sync below, which re-resolves each row to a tab that is
  // actually available -- otherwise Advanced could select a tab that is not there.
  setHidden(elements.advancedOtelSubTab, !state.otelAvailable);
  setHidden(elements.advancedDocumentSubTab, !state.settingsDocumentAvailable);
  syncSettingsTabAvailability();
}

function renderMetricRegistry() {
  if (!elements.metricsSettingsGroups) return;
  elements.metricsSettingsGroups.replaceChildren();
  elements.metricsSettingsSubtabs?.replaceChildren();
  // One secondary tab per METRIC_REGISTRY family, built from the same grouping
  // that builds the panels — so the tabs cannot drift from the metrics they
  // select. Keys are folded to a DOM-id-safe form and de-duplicated first.
  const groups = groupMetricRegistry(state.metricRegistry);
  const familyKeys = metricFamilyKeys(groups.map((group) => group.family));
  for (const [index, group] of groups.entries()) {
    const familyKey = familyKeys[index];
    const panelId = `settings-subpanel-metrics-${familyKey}`;
    const tabId = `settings-subtab-metrics-${familyKey}`;

    const fieldset = document.createElement("fieldset");
    fieldset.className = "settings-group metric-family";
    const legend = document.createElement("legend");
    legend.textContent = group.family;
    const toggle = document.createElement("button");
    toggle.className = "mini-button secondary metric-family-toggle";
    toggle.type = "button";
    toggle.dataset.metricFamilyToggle = group.family;
    toggle.textContent = "Toggle all";
    legend.append(toggle);
    fieldset.append(legend);

    for (const metric of group.metrics) {
      const label = document.createElement("label");
      label.className = "metric-setting-row";
      const checkbox = document.createElement("input");
      checkbox.type = "checkbox";
      // An on/off setting, not a member of a set: announce it as a switch.
      checkbox.role = "switch";
      checkbox.checked = metric.disabled !== true;
      checkbox.dataset.metricName = metric.name;
      checkbox.addEventListener("input", markSettingsDirty);
      const detail = document.createElement("span");
      const head = document.createElement("span");
      head.className = "metric-head";
      const name = document.createElement("code");
      name.textContent = metric.name;
      const unit = document.createElement("small");
      unit.textContent = metric.unit ?? "";
      head.append(name, unit);
      const description = document.createElement("small");
      description.className = "metric-description";
      description.textContent = metric.description ?? "";
      detail.append(head, description);
      label.append(checkbox, detail);
      fieldset.append(label);
    }

    toggle.addEventListener("click", () => {
      const checkboxes = Array.from(fieldset.querySelectorAll("[data-metric-name]"));
      const checked = !checkboxes.every((checkbox) => checkbox.checked);
      for (const checkbox of checkboxes) checkbox.checked = checked;
      markSettingsDirty();
    });

    // Hidden by default; syncSettingsSubTabs() below reveals the remembered one.
    // Never removed from the document -- see the ADR 0033 note above
    // settingsSubTabsFor(): a detached checkbox still answers `.checked`.
    const panel = document.createElement("div");
    panel.className = "settings-subtab-panel";
    panel.id = panelId;
    panel.role = "tabpanel";
    panel.hidden = true;
    panel.dataset.settingsSubpanel = familyKey;
    panel.dataset.subtabParent = "metrics";
    panel.setAttribute("aria-labelledby", tabId);
    panel.append(fieldset);
    elements.metricsSettingsGroups.append(panel);

    const tab = document.createElement("button");
    tab.className = "settings-subtab";
    tab.id = tabId;
    tab.type = "button";
    tab.role = "tab";
    tab.tabIndex = -1;
    tab.setAttribute("aria-selected", "false");
    tab.setAttribute("aria-controls", panelId);
    tab.dataset.settingsSubtab = familyKey;
    tab.dataset.subtabParent = "metrics";
    tab.textContent = group.family;
    elements.metricsSettingsSubtabs?.append(tab);
  }

  // The row exists only now, so its remembered selection can only be applied
  // now; syncSettingsTabAvailability() ran before the registry arrived.
  selectSettingsSubTab("metrics", state.activeSettingsSubTabs.metrics ?? readStoredSettingsSubTabs().metrics, {
    persist: false,
  });

  const unknown = state.unknownDisabledMetrics;
  setHidden(elements.metricsSettingsUnknown, unknown.length === 0);
  if (elements.metricsSettingsUnknownList) {
    elements.metricsSettingsUnknownList.replaceChildren();
    for (const metricName of unknown) {
      const item = document.createElement("li");
      const code = document.createElement("code");
      code.textContent = metricName;
      item.append(code);
      elements.metricsSettingsUnknownList.append(item);
    }
  }
}

async function fetchMetricRegistry() {
  try {
    const response = await fetch(apiPath("/api/otel/metrics"), { cache: "no-store" });
    if (!response.ok) throw new Error("metrics unavailable");
    const document = await response.json();
    if (!Array.isArray(document?.metrics)) throw new Error("invalid metrics response");
    state.metricRegistry = document.metrics;
    state.unknownDisabledMetrics = Array.isArray(document.unknown)
      ? document.unknown
          .map((entry) => typeof entry === "string" ? entry : entry?.name)
          .filter((name) => typeof name === "string")
      : [];
    state.metricsAvailable = true;
    renderMetricRegistry();
  } catch {
    state.metricsAvailable = false;
    state.metricRegistry = [];
    state.unknownDisabledMetrics = [];
    elements.metricsSettingsGroups?.replaceChildren();
  }
  if (state.pendingSettingsTab !== null) {
    state.activeSettingsTab = state.pendingSettingsTab;
    state.pendingSettingsTab = null;
  }
  syncSettingsTabAvailability();
}

function collectDaemonSettingsFromForm() {
  const retentionLadder = state.retentionLadderAvailable
    ? {
        l1: { keepDays: numberControlValue(elements.daemonL1KeepDays, 3) },
        l2: { keepDays: numberControlValue(elements.daemonL2KeepDays, 30) },
        l3: {
          enabled: Boolean(elements.daemonL3Enabled?.checked),
          keepDays: numberControlValue(elements.daemonL3KeepDays, 90),
        },
        l4: {
          enabled: Boolean(elements.daemonL4Enabled?.checked),
          keepDays: elements.daemonL4Forever?.checked
            ? 0
            : numberControlValue(elements.daemonL4KeepDays, 730),
        },
        detailIntervalSec: numberControlValue(elements.daemonDetailIntervalSec, 60),
        processFastKeepHours: numberControlValue(elements.daemonProcessFastKeepHours, 24),
        archive: {
          queryable: Boolean(elements.daemonArchiveQueryable?.checked),
          cold: Boolean(elements.daemonArchiveCold?.checked),
          coldAfterMonths: numberControlValue(elements.daemonArchiveColdAfterMonths, 12),
          directory: elements.daemonArchiveDirectory?.value ?? "",
        },
        diskCheck: {
          intervalMinutes: numberControlValue(elements.daemonDiskCheckIntervalMinutes, 60),
          minFreeBytes: Math.round(
            numericControlValue(elements.daemonDiskCheckMinFreeGib, 5) * 1024 * 1024 * 1024,
          ),
        },
      }
    : cloneSettings(state.daemonSettings).retentionLadder;
  const retentionHours = state.retentionLadderAvailable
    ? retentionLadder.l1.keepDays * 24
    : numberControlValue(elements.daemonRetentionHours, state.daemonSettings.retentionHours);
  const rollupRetentionDays = state.retentionLadderAvailable
    ? retentionLadder.l2.keepDays
    : numberControlValue(elements.daemonRollupRetentionDays, state.daemonSettings.rollupRetentionDays);
  let otel = cloneSettings(state.daemonSettings).otel;
  if (state.otelAvailable) {
    const parsedAttributes = parseResourceAttributes(elements.daemonOtelResourceAttributes?.value ?? "");
    state.otelResourceAttributeErrors = parsedAttributes.errors;
    otel = {
      ...otel,
      enabled: Boolean(elements.daemonOtelEnabled?.checked),
      endpoint: elements.daemonOtelEndpoint?.value ?? "",
      intervalSec: numberControlValue(elements.daemonOtelIntervalSec, 60),
      headersEnvVar: elements.daemonOtelHeadersEnvVar?.value ?? "",
      allSensors: Boolean(elements.daemonOtelAllSensors?.checked),
      serviceName: elements.daemonOtelServiceName?.value ?? "",
      resourceAttributes: parsedAttributes.attributes,
      disabledMetrics: state.metricsAvailable
        ? disabledMetricsFromSelection(
            state.metricRegistry,
            Array.from(elements.metricsSettingsGroups?.querySelectorAll("[data-metric-name]") ?? [])
              .filter((checkbox) => checkbox.checked)
              .map((checkbox) => checkbox.dataset.metricName),
            state.unknownDisabledMetrics,
          )
        : [...(otel.disabledMetrics ?? [])],
    };
  }
  let thermal = cloneSettings(state.daemonSettings).thermal;
  if (state.thermalAvailable) {
    thermal = {
      enabled: Boolean(elements.daemonThermalEnabled?.checked),
      extraChips: parseThermalExtraChips(elements.daemonThermalExtraChips?.value ?? ""),
    };
  }
  let alerts = cloneSettings(state.daemonSettings).alerts;
  if (state.alertsAvailable) {
    alerts = {
      enabled: Boolean(elements.daemonAlertsEnabled?.checked),
      webhookUrl: (elements.daemonAlertsWebhookUrl?.value ?? "").trim(),
      headersEnvVar: (elements.daemonAlertsHeadersEnvVar?.value ?? "").trim(),
      consecutiveTicks: numberControlValue(elements.daemonAlertsConsecutiveTicks, 3),
      cooldownSec: numberControlValue(elements.daemonAlertsCooldownSec, 300),
      notifyRecovery: Boolean(elements.daemonAlertsNotifyRecovery?.checked),
      disks: Boolean(elements.daemonAlertsDisks?.checked),
      temperature: Boolean(elements.daemonAlertsTemperature?.checked),
    };
  }
  let interfaces = cloneSettings(state.daemonSettings).interfaces;
  if (state.interfacesAvailable) {
    interfaces = {
      mcpEnabled: Boolean(elements.daemonInterfacesMcpEnabled?.checked),
      externalApiEnabled: Boolean(elements.daemonInterfacesExternalApiEnabled?.checked),
    };
  }
  const mode = state.modeAvailable
    ? (elements.daemonMode?.value ?? "full")
    : state.daemonSettings.mode;
  let exportSettings = cloneSettings(state.daemonSettings).export;
  if (state.exportAvailable) {
    exportSettings = {
      enabled: Boolean(elements.daemonExportEnabled?.checked),
      destination: elements.daemonExportDestination?.value ?? "local",
      format: elements.daemonExportFormat?.value ?? "jsonl",
      compression: elements.daemonExportCompression?.value ?? "gzip",
      intervalSec: numberControlValue(elements.daemonExportIntervalSec, 300),
      windowSec: numberControlValue(elements.daemonExportWindowSec, 300),
      prefix: (elements.daemonExportPrefix?.value ?? "").trim(),
      localDir: (elements.daemonExportLocalDir?.value ?? "").trim(),
      s3Endpoint: (elements.daemonExportS3Endpoint?.value ?? "").trim(),
      s3Region: (elements.daemonExportS3Region?.value ?? "").trim(),
      s3Bucket: (elements.daemonExportS3Bucket?.value ?? "").trim(),
      s3AccessKeyEnv: (elements.daemonExportS3AccessKeyEnv?.value ?? "").trim(),
      s3SigningKeyEnv: (elements.daemonExportS3SigningKeyEnv?.value ?? "").trim(),
      s3PathStyle: Boolean(elements.daemonExportS3PathStyle?.checked),
      azureAccount: (elements.daemonExportAzureAccount?.value ?? "").trim(),
      azureContainer: (elements.daemonExportAzureContainer?.value ?? "").trim(),
      azureSasEnv: (elements.daemonExportAzureSasEnv?.value ?? "").trim(),
      scpTarget: (elements.daemonExportScpTarget?.value ?? "").trim(),
      scpPort: numberControlValue(elements.daemonExportScpPort, 22),
      scpIdentityFile: (elements.daemonExportScpIdentityFile?.value ?? "").trim(),
    };
  }
  return {
    ...cloneSettings(state.daemonSettings),
    mode,
    defaultTheme: elements.daemonDefaultTheme?.value ?? "midnight",
    defaultLayout: elements.daemonDefaultLayout?.value ?? "standard",
    defaultGraphMode: elements.daemonDefaultGraph?.value ?? "line",
    defaultHistoryWindow: elements.daemonDefaultWindow?.value ?? "live",
    pollIntervalMs: numberControlValue(elements.daemonPollInterval, DEFAULT_POLL_MS),
    retentionHours,
    rollupRetentionDays,
    retentionLadder,
    otel,
    thermal,
    ...(state.thermalAvailable && state.daemonSettings.driveTemps && {
      driveTemps: { nvme: Boolean(elements.daemonDriveNvme?.checked), sata: Boolean(elements.daemonDriveSata?.checked) },
    }),
    ...(state.thermalAvailable && state.daemonSettings.fans && {
      fans: {
        enabled: Boolean(elements.daemonFanEnabled?.checked),
        chips: parseThermalExtraChips(elements.daemonFanChips?.value ?? ""),
      },
    }),
    alerts,
    interfaces,
    export: exportSettings,
    targetDatabaseBytes: numberControlValue(elements.daemonDbBudgetMib, 128) * 1024 * 1024,
    topProcessCount: numberControlValue(elements.daemonTopProcessCount, DEFAULT_TOP_PROCESS_COUNT),
    filesystems: {
      includeContainerMounts: Boolean(elements.daemonIncludeContainerMounts?.checked),
      sampleChangeThresholdBytes: state.retentionLadderAvailable
        ? numberControlValue(elements.daemonFsChangeThresholdMib, 1_024) * 1024 * 1024
        : state.daemonSettings.filesystems.sampleChangeThresholdBytes,
      sampleHeartbeatMinutes: state.retentionLadderAvailable
        ? numberControlValue(elements.daemonFsHeartbeatMinutes, 15)
        : state.daemonSettings.filesystems.sampleHeartbeatMinutes,
    },
    redactionDefault: Boolean(elements.daemonRedactionDefault?.checked),
    thresholds: {
      cpuWarn: numberControlValue(elements.daemonCpuWarn, 80),
      cpuCritical: numberControlValue(elements.daemonCpuCritical, 95),
      memoryWarn: numberControlValue(elements.daemonMemoryWarn, 85),
      memoryCritical: numberControlValue(elements.daemonMemoryCritical, 95),
      diskWarn: numberControlValue(elements.daemonDiskWarn, 85),
      diskCritical: numberControlValue(elements.daemonDiskCritical, 95),
      loadWarn: numberControlValue(elements.daemonLoadWarn, 80),
      loadCritical: numberControlValue(elements.daemonLoadCritical, 100),
      pressureWarn: numberControlValue(elements.daemonPressureWarn, 10),
      pressureCritical: numberControlValue(elements.daemonPressureCritical, 25),
    },
    enabledSections: {
      status: Boolean(elements.daemonSectionStatus?.checked),
      overview: Boolean(elements.daemonSectionOverview?.checked),
      gpu: Boolean(elements.daemonSectionGpu?.checked),
      thermals: Boolean(elements.daemonSectionThermals?.checked),
      history: Boolean(elements.daemonSectionHistory?.checked),
      filesystem: Boolean(elements.daemonSectionFilesystem?.checked),
      pressure: Boolean(elements.daemonSectionPressure?.checked),
      processes: Boolean(elements.daemonSectionProcesses?.checked),
    },
  };
}

function readStoredVisibleSeries() {
  const stored = readStoredJson(STORAGE_KEYS.visibleSeries, null);
  if (!Array.isArray(stored)) return new Set(HISTORY_METRICS.map((metric) => metric.key));
  const values = stored.filter((key) => HISTORY_SERIES_KEYS.has(key));
  return new Set(values.length === 0 ? HISTORY_METRICS.map((metric) => metric.key) : values);
}

function syncVisibleSeriesControls() {
  for (const input of elements.historySeriesInputs) {
    input.checked = state.visibleSeries.has(input.dataset.historySeries);
  }
}

function persistVisibleSeries() {
  storeJson(STORAGE_KEYS.visibleSeries, Array.from(state.visibleSeries));
}

function syncProcessControls() {
  setControlValue(elements.processSearch, state.processFilter);
  setControlValue(elements.processDensity, state.processDensity);
  if (elements.processPanel) elements.processPanel.dataset.density = state.processDensity;
  syncProcessSortButtons();
}

function applyInitialBrowserSettings(settings) {
  const graphModes = new Set(Object.keys(GRAPH_MODES));
  applyTheme(REQUESTED_THEME ?? readStoredValue(STORAGE_KEYS.theme, settings.defaultTheme, THEMES), { persist: false });
  setAlertColumns(readStoredValue(STORAGE_KEYS.alertColumns, "3", ALERT_COLUMNS_SET), { persist: false });
  setAlertSpeed(readStoredValue(STORAGE_KEYS.alertSpeed, "priority", ALERT_SPEED_SET), { persist: false });
  setThermalRollSec(readStoredValue(STORAGE_KEYS.thermalRollSec, "0", ROLLING_INTERVAL_SET), { persist: false });
  setSecondaryRollSec(readStoredValue(STORAGE_KEYS.secondaryRollSec, "0", ROLLING_INTERVAL_SET), { persist: false });
  applyLayout(REQUESTED_LAYOUT ?? readStoredValue(STORAGE_KEYS.layout, settings.defaultLayout ?? "standard", LAYOUT_SET), {
    persist: false,
  });
  setGraphMode(readStoredValue(STORAGE_KEYS.graphMode, settings.defaultGraphMode, graphModes), { persist: false });
  setHistoryWindow(readStoredValue(STORAGE_KEYS.historyWindow, settings.defaultHistoryWindow, HISTORY_WINDOW_KEYS), {
    fetch: false,
    persist: false,
  });
  state.visibleSeries = readStoredVisibleSeries();
  syncVisibleSeriesControls();
  state.processFilter = readStoredString(STORAGE_KEYS.processFilter, "");
  const storedSort = readStoredJson(STORAGE_KEYS.processSort, state.processSort);
  if (storedSort && PROCESS_SORT_KEYS.has(storedSort.key)) {
    state.processSort = {
      key: storedSort.key,
      direction: storedSort.direction === "asc" ? "asc" : "desc",
    };
  }
  state.processView = readStoredValue(STORAGE_KEYS.processView, DEFAULT_PROCESS_VIEW, PROCESS_VIEW_KEYS);
  state.processGroupMode = readStoredValue(STORAGE_KEYS.processGroupMode, "flat", PROCESS_GROUP_MODES);
  state.processDensity = readStoredValue(STORAGE_KEYS.processDensity, "comfortable", PROCESS_DENSITIES);
  state.filesystemShowSystem = readStoredBoolean(STORAGE_KEYS.filesystemShowSystem, false);
  setCheckboxValue(elements.filesystemShowSystem, state.filesystemShowSystem);
  state.thermalViewMode = readStoredValue(STORAGE_KEYS.thermalViewMode, "cards", THERMAL_VIEW_MODES);
  state.thermalSortMode = readStoredValue(STORAGE_KEYS.thermalSortMode, "headroom", THERMAL_SORT_MODES);
  state.thermalCollapsed = readStoredBoolean(STORAGE_KEYS.thermalCollapsed, false);
  syncProcessControls();
}

async function fetchSettings() {
  try {
    const response = await fetch(apiPath("/api/settings"), { cache: "no-store" });
    if (!response.ok) throw new Error(`Settings failed with HTTP ${response.status}`);
    const document = await response.json();
    state.retentionLadderAvailable = ladderCapabilityFrom(document);
    state.otelAvailable = otelCapabilityFrom(document);
    state.thermalAvailable = thermalCapabilityFrom(document);
    state.alertsAvailable = alertsCapabilityFrom(document);
    state.interfacesAvailable = interfacesCapabilityFrom(document);
    state.exportAvailable = exportCapabilityFrom(document);
    state.modeAvailable = modeCapabilityFrom(document);
    const settings = normalizeSettings(document);
    populateDaemonSettings(settings);
    if (!state.retentionLadderAvailable) {
      setText(elements.historyLadderUnavailable, "History ladder — Rust daemon only.");
    }
    renderSettingsStatus("Daemon defaults loaded.");
    return settings;
  } catch (error) {
    state.retentionLadderAvailable = ladderCapabilityFrom(null);
    state.otelAvailable = otelCapabilityFrom(null);
    state.thermalAvailable = thermalCapabilityFrom(null);
    state.alertsAvailable = alertsCapabilityFrom(null);
    state.interfacesAvailable = interfacesCapabilityFrom(null);
    state.exportAvailable = exportCapabilityFrom(null);
    state.modeAvailable = modeCapabilityFrom(null);
    const settings = cloneSettings(DEFAULT_DAEMON_SETTINGS);
    populateDaemonSettings(settings);
    setText(elements.historyLadderUnavailable, "Settings unavailable — ladder controls hidden.");
    renderSettingsStatus(error instanceof Error ? error.message : "Settings unavailable.");
    return settings;
  }
}

function restartPollingTimer() {
  if (!state.timer) return;
  window.clearInterval(state.timer);
  state.timer = window.setInterval(fetchSnapshot, state.pollMs);
}

async function responseErrorMessage(response, fallback) {
  try {
    const body = await response.json();
    if (typeof body?.error === "string" && body.error.length > 0) return body.error;
  } catch {
    // A non-JSON error body still receives the endpoint-specific fallback.
  }
  return fallback;
}

function candidateLadderFromDocument(importedDocument) {
  const importedSettings = importedDocument?.settings;
  const mergedSettings =
    importedSettings && typeof importedSettings === "object"
      ? { ...state.settingsBaseline, ...importedSettings }
      : state.settingsBaseline;
  return normalizeSettings(mergedSettings).retentionLadder;
}

function planHasDeletions(plan) {
  return Object.values(plan?.wouldDelete ?? {}).some((value) => {
    const count = Number(value);
    return Number.isFinite(count) && count !== 0;
  });
}

async function previewSettingsImport(document) {
  const response = await settingsFetch(apiPath("/api/settings/import?dryRun=true"), {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(document),
  });
  if (!response.ok) {
    throw new Error(await responseErrorMessage(response, `Settings import failed with HTTP ${response.status}`));
  }
  return response.json();
}

function invalidateAdvancedDocumentValidation() {
  state.advancedValidatedText = null;
  state.advancedValidationSucceeded = false;
  if (elements.applyAdvancedSettingsButton) elements.applyAdvancedSettingsButton.disabled = true;
  if (elements.settingsValidationSummary?.dataset.status === "valid") renderSettingsValidation([]);
}

async function loadAdvancedSettingsDocument() {
  try {
    const response = await fetch(apiPath("/api/settings/export"), { cache: "no-store" });
    if (!response.ok) throw new Error("settings document unavailable");
    const document = await response.json();
    state.settingsDocumentAvailable = true;
    setControlValue(elements.advancedSettingsDocument, JSON.stringify(document, null, 2));
  } catch {
    state.settingsDocumentAvailable = false;
    setControlValue(elements.advancedSettingsDocument, "");
  }
  invalidateAdvancedDocumentValidation();
  syncRetentionLadderAvailability();
}

async function validateAdvancedSettingsDocument() {
  const integrity = settingsIntegrityErrors(
    brokenSettingsControls([{ name: "Advanced settings document", node: elements.advancedSettingsDocument }]),
  );
  if (integrity.length > 0) {
    invalidateAdvancedDocumentValidation();
    renderSettingsValidation(integrity);
    renderSettingsStatus("Nothing was validated: reload the dashboard.");
    return;
  }
  const text = elements.advancedSettingsDocument?.value ?? "";
  invalidateAdvancedDocumentValidation();
  let document;
  try {
    document = JSON.parse(text);
  } catch (error) {
    const detail = error instanceof Error ? error.message : "unknown parse error";
    renderSettingsValidation([`Advanced document is not JSON: ${detail}`]);
    renderSettingsStatus("Document validation failed.");
    return;
  }

  try {
    const plan = await previewSettingsImport(document);
    if (plan.valid === false) {
      renderSettingsValidation(Array.isArray(plan.errors) ? plan.errors : ["The daemon rejected the document."]);
      renderSettingsStatus("Document validation failed.");
      return;
    }
    if (!isValidImportPlan(plan)) {
      renderSettingsValidation(["The daemon returned an invalid validation response."]);
      renderSettingsStatus("Document validation failed.");
      return;
    }
    const changedKeys = Array.isArray(plan.changedKeys) ? plan.changedKeys : [];
    renderSettingsValidation(
      [changedKeys.length > 0 ? `Would apply: ${changedKeys.join(", ")}.` : "No settings changes."],
      { outcome: true },
    );
    state.advancedValidatedText = text;
    state.advancedValidationSucceeded = true;
    if (elements.applyAdvancedSettingsButton) {
      elements.applyAdvancedSettingsButton.disabled = !advancedDocumentApplyAllowed(
        elements.advancedSettingsDocument?.value ?? "",
        state.advancedValidatedText,
        state.advancedValidationSucceeded,
      );
    }
    renderSettingsStatus("Document validated by the daemon.");
  } catch (error) {
    renderSettingsValidation([error instanceof Error ? error.message : "Document validation failed."]);
    renderSettingsStatus("Document validation failed.");
  }
}

async function applyAdvancedSettingsDocument() {
  const integrity = settingsIntegrityErrors(
    brokenSettingsControls([{ name: "Advanced settings document", node: elements.advancedSettingsDocument }]),
  );
  if (integrity.length > 0) {
    invalidateAdvancedDocumentValidation();
    renderSettingsValidation(integrity);
    renderSettingsStatus("Nothing was saved: reload the dashboard.");
    return;
  }
  const text = elements.advancedSettingsDocument?.value ?? "";
  if (!advancedDocumentApplyAllowed(text, state.advancedValidatedText, state.advancedValidationSucceeded)) {
    invalidateAdvancedDocumentValidation();
    renderSettingsStatus("Validate the current document before applying it.");
    return;
  }
  if (elements.applyAdvancedSettingsButton) elements.applyAdvancedSettingsButton.disabled = true;
  let document;
  try {
    document = JSON.parse(text);
  } catch (error) {
    invalidateAdvancedDocumentValidation();
    const detail = error instanceof Error ? error.message : "unknown parse error";
    renderSettingsValidation([`Advanced document is not JSON: ${detail}`]);
    return;
  }
  try {
    const response = await settingsFetch(apiPath("/api/settings/import"), {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(document),
    });
    if (!response.ok) {
      invalidateAdvancedDocumentValidation();
      renderSettingsValidation([
        await responseErrorMessage(response, `Settings import failed with HTTP ${response.status}`),
      ]);
      return;
    }
    const result = await response.json();
    state.retentionLadderAvailable = ladderCapabilityFrom(result.settings);
    state.otelAvailable = otelCapabilityFrom(result.settings);
    state.thermalAvailable = thermalCapabilityFrom(result.settings);
    state.alertsAvailable = alertsCapabilityFrom(result.settings);
    state.interfacesAvailable = interfacesCapabilityFrom(result.settings);
    state.exportAvailable = exportCapabilityFrom(result.settings);
    state.modeAvailable = modeCapabilityFrom(result.settings);
    populateDaemonSettings(normalizeSettings(result.settings));
    state.settingsDirty = false;
    renderSettingsDirtyIndicator();
    restartPollingTimer();
    await fetchHistoryCoverage({ force: true });
    const changedKeys = Array.isArray(result.changedKeys) ? result.changedKeys : [];
    renderSettingsValidation([`Applied: ${changedKeys.length > 0 ? changedKeys.join(", ") : "no changes"}.`], {
      outcome: true,
    });
    renderSettingsStatus("Settings document applied.");
    await Promise.all([loadAdvancedSettingsDocument(), fetchMetricRegistry()]);
  } catch (error) {
    invalidateAdvancedDocumentValidation();
    renderSettingsValidation([error instanceof Error ? error.message : "Settings import failed."]);
    renderSettingsStatus("Settings document apply failed.");
  }
}

function revealSettingsError() {
  const input = elements.daemonPollInterval;
  if (input?.isConnected && input.getAttribute("aria-invalid") === "true" &&
      elements.daemonPollError?.textContent === state.settingsErrors[0]) {
    selectSettingsTab("general", { userInitiated: true });
    selectSettingsSubTab("general", "daemon");
    input.focus({ preventScroll: true });
    input.closest("label")?.scrollIntoView({ block: "center" });
    return;
  }
  elements.settingsValidationSummary?.focus();
}

async function saveDaemonSettings() {
  const settings = collectDaemonSettingsFromForm();
  if (validateDaemonSettings(settings).length > 0) {
    renderSettingsStatus("Fix validation errors before saving.");
    revealSettingsError();
    return;
  }
  let historyChanges = [];
  let hasDeletions = false;
  if (state.retentionLadderAvailable) {
    try {
      const plan = await previewSettingsImport({
        tinytopConfigVersion: 1,
        settings: settingsPutPayload(
          settings,
          true,
          state.otelAvailable,
          state.thermalAvailable,
          state.alertsAvailable,
          state.interfacesAvailable,
          state.exportAvailable,
          state.modeAvailable,
        ),
      });
      if (plan.valid === false) {
        renderSettingsValidation(Array.isArray(plan.errors) ? plan.errors : []);
        return;
      }
      if (!isValidImportPlan(plan)) {
        renderSettingsStatus("Nothing was saved: the daemon sent an invalid preview.");
        return;
      }
      historyChanges = describeImportPlan(plan, settings.retentionLadder, state.settingsBaseline, {
        includeOtherChanges: false,
      });
      hasDeletions = planHasDeletions(plan);
    } catch (error) {
      const reason = error instanceof Error ? error.message : "request failed";
      renderSettingsStatus(`Nothing was saved: ${reason}`);
      return;
    }
  }
  if (historyChanges.length > 0) {
    const accepted = await requestConfirmation({
      title: "Confirm settings changes?",
      message: `Saving these settings changes history retention: ${historyChanges.join("; ")}`,
      confirmLabel: "Save changes",
      tone: hasDeletions ? "danger" : "default",
    });
    if (!accepted) {
      renderSettingsStatus("Settings change cancelled.");
      return;
    }
  }
  if (elements.saveSettingsButton) elements.saveSettingsButton.disabled = true;
  renderSettingsStatus("Saving daemon defaults.");
  try {
    const response = await settingsFetch(apiPath("/api/settings"), {
      method: "PUT",
      headers: {
        "content-type": "application/json",
      },
      body: JSON.stringify(
        settingsPutPayload(
          settings,
          state.retentionLadderAvailable,
          state.otelAvailable,
          state.thermalAvailable,
          state.alertsAvailable,
          state.interfacesAvailable,
          state.exportAvailable,
          state.modeAvailable,
        ),
      ),
    });
    if (!response.ok) {
      throw new Error(
        await responseErrorMessage(response, `Settings save failed with HTTP ${response.status}`),
      );
    }
    const savedDocument = await response.json();
    state.retentionLadderAvailable = ladderCapabilityFrom(savedDocument);
    state.otelAvailable = otelCapabilityFrom(savedDocument);
    state.thermalAvailable = thermalCapabilityFrom(savedDocument);
    state.alertsAvailable = alertsCapabilityFrom(savedDocument);
    state.interfacesAvailable = interfacesCapabilityFrom(savedDocument);
    state.exportAvailable = exportCapabilityFrom(savedDocument);
    state.modeAvailable = modeCapabilityFrom(savedDocument);
    const saved = normalizeSettings(savedDocument);
    populateDaemonSettings(saved);
    state.settingsDirty = false;
    renderSettingsDirtyIndicator();
    restartPollingTimer();
    await Promise.all([fetchHistoryCoverage({ force: true }), fetchVersion()]);
    renderSettingsStatus("Daemon defaults saved.");
  } catch (error) {
    renderSettingsStatus(error instanceof Error ? error.message : "Settings save failed.");
  } finally {
    if (elements.saveSettingsButton) elements.saveSettingsButton.disabled = false;
  }
}

async function exportSettings() {
  try {
    const response = await fetch(apiPath("/api/settings/export"), { cache: "no-store" });
    if (!response.ok) {
      renderSettingsStatus(`Settings export failed with HTTP ${response.status}`);
      return;
    }
    const filename = exportFilenameFrom(
      response.headers.get("content-disposition"),
      "tinytop-settings.json",
    );
    const downloadUrl = URL.createObjectURL(await response.blob());
    try {
      const link = document.createElement("a");
      link.href = downloadUrl;
      link.download = filename;
      link.hidden = true;
      document.body.append(link);
      link.click();
      link.remove();
    } finally {
      URL.revokeObjectURL(downloadUrl);
    }
    renderSettingsStatus(`Settings exported as ${filename}.`);
  } catch (error) {
    renderSettingsStatus(error instanceof Error ? error.message : "Settings export failed.");
  }
}

async function importSettingsFile(file) {
  let importedDocument;
  try {
    importedDocument = JSON.parse(await file.text());
  } catch (error) {
    const message = error instanceof Error ? error.message : "Unknown parse error";
    renderSettingsValidation([`Import file is not JSON: ${message}`]);
    renderSettingsStatus("Import refused — fix the document and retry.");
    return;
  }

  let plan;
  try {
    plan = await previewSettingsImport(importedDocument);
  } catch (error) {
    renderSettingsStatus(error instanceof Error ? error.message : "Settings import failed.");
    return;
  }
  if (plan.valid === false) {
    renderSettingsValidation(Array.isArray(plan.errors) ? plan.errors : []);
    renderSettingsStatus("Import refused — fix the document and retry.");
    return;
  }
  if (!isValidImportPlan(plan)) {
    renderSettingsStatus("Settings import failed: invalid dry-run response");
    return;
  }
  renderSettingsValidation([]);

  const candidateLadder = candidateLadderFromDocument(importedDocument);
  const accepted = await requestConfirmation({
    title: "Import settings?",
    message: describeImportPlan(plan, candidateLadder, state.settingsBaseline).join("; "),
    confirmLabel: "Import",
    tone: planHasDeletions(plan) ? "danger" : "default",
  });
  if (!accepted) return;

  try {
    const response = await settingsFetch(apiPath("/api/settings/import"), {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(importedDocument),
    });
    if (!response.ok) {
      renderSettingsStatus(
        await responseErrorMessage(response, `Settings import failed with HTTP ${response.status}`),
      );
      return;
    }
    const result = await response.json();
    state.retentionLadderAvailable = ladderCapabilityFrom(result.settings);
    state.otelAvailable = otelCapabilityFrom(result.settings);
    state.thermalAvailable = thermalCapabilityFrom(result.settings);
    state.alertsAvailable = alertsCapabilityFrom(result.settings);
    state.interfacesAvailable = interfacesCapabilityFrom(result.settings);
    state.exportAvailable = exportCapabilityFrom(result.settings);
    state.modeAvailable = modeCapabilityFrom(result.settings);
    populateDaemonSettings(normalizeSettings(result.settings));
    state.settingsDirty = false;
    renderSettingsDirtyIndicator();
    renderSettingsValidation([]);
    restartPollingTimer();
    await fetchHistoryCoverage({ force: true });
    const changedKeys = Array.isArray(result.changedKeys) ? result.changedKeys.length : 0;
    renderSettingsStatus(`Settings imported (${changedKeys} keys changed).`);
  } catch (error) {
    renderSettingsStatus(error instanceof Error ? error.message : "Settings import failed.");
  }
}

function renderSamplerHealth(sampler) {
  const health = describeSamplerHealth(sampler);
  setText(elements.infoSamplerTick, health.tickText);
  setText(elements.infoSamplerMaintenance, health.maintenanceText);
  setText(elements.infoSamplerLag, health.lagText);
  setText(elements.infoSamplerPoll, health.pollText);
}

async function fetchFilesystemHistory({ force = false } = {}) {
  if (state.filesystemHistoryInFlight) return;
  const now = Date.now();
  if (!force && now - state.filesystemHistoryFetchedAtMs < 60_000) return;
  state.filesystemHistoryInFlight = true;
  try {
    const sinceMs = now - 24 * 60 * 60 * 1_000;
    const response = await fetch(
      apiPath(`/api/history/filesystems?sinceMs=${sinceMs}&limit=500`),
      { cache: "no-store" },
    );
    if (!response.ok) return;
    const payload = await response.json();
    if (Array.isArray(payload?.filesystems)) {
      state.filesystemHistory = payload.filesystems;
      state.filesystemHistoryFetchedAtMs = Date.now();
      if (state.lastSnapshot?.filesystems) {
        renderFilesystems(state.lastSnapshot.filesystems);
      }
    }
  } catch {
    // Legacy Bun and older daemons omit /api/history/filesystems; sparklines stay hidden.
  } finally {
    state.filesystemHistoryInFlight = false;
  }
}

function renderStalenessBanner(snapshot) {
  const verdict = evaluateSampleStaleness(snapshot, state.pollMs, Date.now());
  if (elements.stalenessBanner) {
    setText(elements.stalenessBanner, verdict.stale ? verdict.message : "");
    setHidden(elements.stalenessBanner, !verdict.stale);
  }
  return verdict;
}

async function fetchSnapshot() {
  if (state.loading || state.paused) return;
  state.loading = true;
  try {
    const response = await fetch(apiPath("/api/snapshot"), { cache: "no-store" });
    if (!response.ok) throw new Error(`Snapshot failed with HTTP ${response.status}`);
    const snapshot = await response.json();
    const platformChanged = state.lastSnapshot?.identity?.platform !== snapshot.identity?.platform;
    state.lastSnapshot = snapshot;
    if (platformChanged) syncRetentionLadderAvailability();
    state.lastSnapshotAtMs = Date.now();
    if (snapshot?.sampler) {
      state.samplerHealth = snapshot.sampler;
    }
    setHidden(elements.statusMessage, true);
    renderSnapshot(snapshot);
    renderOperatorStatus(snapshot);
    renderSamplerHealth(state.samplerHealth);
    const staleness = renderStalenessBanner(snapshot);
    void fetchHistoryCoverage();
    void fetchFilesystemHistory();
    setLiveStatus(staleness.stale ? "stale" : "live", staleness.stale ? "Stale" : "Live");
  } catch (error) {
    setHidden(elements.statusMessage, false);
    setText(elements.statusMessage, error instanceof Error ? error.message : "Snapshot failed");
    renderOperatorStatus(null, {
      status: "critical",
      stateLabel: "Critical",
      summary: error instanceof Error ? error.message : "Snapshot failed",
      offender: "collector",
      ageMs: state.lastSnapshotAtMs ? Date.now() - state.lastSnapshotAtMs : 0,
    });
    setLiveStatus("error", "Error");
  } finally {
    state.loading = false;
  }
}

async function fetchHistory() {
  return fetchHistoryWindow();
}

function formatCoverageTime(timestampMs) {
  const numeric = Number(timestampMs);
  return Number.isFinite(numeric) && numeric > 0 ? formatSampleDateTime(numeric) : "-";
}

function syncHistoryWindowAvailability(coverage) {
  const unavailableTitle = (window) =>
    window.reason === "runtime"
      ? "History presets beyond 1h need the Rust daemon"
      : `Unavailable: ${window.reason}`;
  for (const button of elements.historyWindowButtons) {
    const window = historyWindowFor(button.dataset.historyWindow, coverage);
    button.disabled = window.disabled;
    button.title = window.disabled ? unavailableTitle(window) : "";
  }
  for (const select of [elements.browserHistoryWindowSetting, elements.daemonDefaultWindow]) {
    if (!select) continue;
    for (const option of select.options) {
      const window = historyWindowFor(option.value, coverage);
      option.disabled = window.disabled;
      option.title = window.disabled ? unavailableTitle(window) : "";
    }
  }

  const fallbackWindow = fallbackWindowKey(state.historyWindowKey, coverage);
  if (fallbackWindow !== state.historyWindowKey) {
    setHistoryWindow(fallbackWindow, { persist: false });
  }
}

function renderTierCoverage(tiers) {
  if (!elements.historyLadderCoverage) return;
  if (!state.retentionLadderAvailable || !Array.isArray(tiers)) {
    elements.historyLadderCoverage.replaceChildren();
    setHidden(elements.historyLadderCoverage, true);
    // The Info tab shows this group on its own, so an absent ladder has to say
    // so rather than leave a legend with nothing under it.
    setHidden(elements.infoTiersUnavailable, false);
    return;
  }
  const cards = tiers.map((tier) => {
    const card = document.createElement("span");
    const name = String(tier?.tier ?? "tier").toUpperCase();
    const count = Math.max(0, Number(tier?.bucketCount ?? 0));
    const keep = tier?.keepDays === 0 ? "forever" : `${Number(tier?.keepDays ?? 0)}d`;
    const value = document.createElement("strong");
    const range = document.createElement("small");
    card.append(document.createTextNode(name), value, range);
    value.textContent = tier?.enabled === false ? "off" : `${keep} · ${count} ${name === "L1" ? "rows" : "buckets"}`;
    range.textContent = `${formatCoverageTime(tier?.oldestMs)} → ${formatCoverageTime(tier?.newestMs)}`;
    return card;
  });
  elements.historyLadderCoverage.replaceChildren(...cards);
  setHidden(elements.historyLadderCoverage, false);
  setHidden(elements.infoTiersUnavailable, true);
}

// One reading, two audiences. The healthy form ("184 GiB free; minimum 5.0 GiB")
// is reference material and lives in Settings > Info. The pressure form ("below
// minimum -- shrink history or free disk") is an ALERT and stays on the
// dashboard, because burying a warning behind two clicks is how it gets missed.
// ADR 0035.
function renderDiskCoverage(disk) {
  const known = Boolean(disk) && typeof disk === "object";
  const pressure = known && Boolean(disk.pressure);
  const text = known ? describeDiskCoverage(disk) : "";

  if (elements.historyDiskPressure) {
    if (pressure) {
      elements.historyDiskPressure.dataset.status = "critical";
      elements.historyDiskPressure.textContent = text;
    }
    setHidden(elements.historyDiskPressure, !pressure);
  }

  if (elements.infoDiskCheck) {
    if (known) {
      elements.infoDiskCheck.dataset.status = pressure ? "critical" : "healthy";
      elements.infoDiskCheck.textContent = text;
    }
    setHidden(elements.infoDiskCheck, !known);
  }
}

function renderArchiveCoverage(archive) {
  if (!elements.historyArchiveStatus) return;
  if (!archive || typeof archive !== "object") {
    setHidden(elements.historyArchiveStatus, true);
    return;
  }
  const queryable = archive.queryable;
  const cold = archive.cold;
  const parts = [];
  if (queryable) {
    parts.push(
      queryable.enabled
        ? `Queryable: ${Number(queryable.bucketCount ?? 0)} buckets · ${formatCoverageTime(queryable.oldestMs)} → ${formatCoverageTime(queryable.newestMs)}`
        : "Queryable: off",
    );
  }
  if (cold) {
    parts.push(
      cold.enabled
        ? `Cold: ${Number(cold.fileCount ?? 0)} files · ${formatBytes(Number(cold.bytes ?? 0))}${cold.exportedUntilMonth ? ` · through ${cold.exportedUntilMonth}` : ""}`
        : "Cold: off",
    );
  }
  elements.historyArchiveStatus.textContent = parts.length > 0 ? `Archive — ${parts.join("; ")}` : "Archive status unavailable";
  setHidden(elements.historyArchiveStatus, false);
}

function renderOtelCoverage(otel) {
  if (!elements.historyOtelStatus) return;
  if (!otel || typeof otel !== "object") {
    setHidden(elements.historyOtelStatus, true);
    return;
  }
  elements.historyOtelStatus.textContent = describeOtelCoverage(otel);
  setHidden(elements.historyOtelStatus, false);
}

function renderInterfacesCliNote(interfacesMeta) {
  if (!elements.interfacesStatusLine) return;
  if (!interfacesMeta || typeof interfacesMeta !== "object" || !state.interfacesAvailable) {
    setHidden(elements.interfacesStatusLine, true);
    return;
  }
  const overrides = [];
  if (interfacesMeta.cliDisableMcp) overrides.push("MCP disabled by --no-mcp");
  if (interfacesMeta.cliDisableApi) overrides.push("External API disabled by --no-api");
  if (elements.daemonInterfacesMcpEnabled) {
    elements.daemonInterfacesMcpEnabled.disabled = Boolean(interfacesMeta.cliDisableMcp);
  }
  if (elements.daemonInterfacesExternalApiEnabled) {
    elements.daemonInterfacesExternalApiEnabled.disabled = Boolean(interfacesMeta.cliDisableApi);
  }
  if (overrides.length > 0) {
    elements.interfacesStatusLine.textContent = `CLI override active for this run: ${overrides.join("; ")}.`;
    setHidden(elements.interfacesStatusLine, false);
  } else {
    elements.interfacesStatusLine.textContent = "";
    setHidden(elements.interfacesStatusLine, true);
  }
}

function renderAlertCoverage(alerts) {
  if (!elements.webhookStatusLine) return;
  const text = describeAlertStatus(alerts);
  setText(elements.webhookStatusLine, text);
  setHidden(elements.webhookStatusLine, text === "" || !state.alertsAvailable);
}

function renderThermalCoverage(thermal) {
  if (!elements.historyThermalStatus) return;
  if (!thermal || typeof thermal !== "object" || thermal.enabled !== true) {
    setHidden(elements.historyThermalStatus, true);
    return;
  }
  const count = formatCount(thermal.sensorCount);
  elements.historyThermalStatus.textContent =
    `Thermals — ${count} ${thermal.sensorCount === 1 ? "sensor" : "sensors"} · ` +
    `${formatCoverageTime(thermal.oldestCapturedAtMs)} → ${formatCoverageTime(thermal.newestCapturedAtMs)}`;
  setHidden(elements.historyThermalStatus, false);
}

function renderHistoryCoverage(coverage) {
  state.historyCoverage = coverage;
  setText(elements.historyOldest, formatCoverageTime(coverage?.oldestCapturedAtMs));
  setText(elements.historyNewest, formatCoverageTime(coverage?.newestCapturedAtMs));
  setText(elements.historyDbSize, formatBytes(Number(coverage?.databaseBytes ?? 0)));
  setText(elements.historyDbBudget, formatBytes(Number(coverage?.targetDatabaseBytes ?? state.daemonSettings.targetDatabaseBytes)));
  setText(
    elements.historyBudgetStatus,
    Number.isFinite(Number(coverage?.databaseBudgetPercent)) ? `${Number(coverage.databaseBudgetPercent).toFixed(1)}%` : "-",
  );
  setText(elements.historyRollups, `${Number(coverage?.rollupBucketCount ?? 0)} buckets`);
  renderTierCoverage(coverage?.tiers);
  renderDiskCoverage(coverage?.disk);
  renderArchiveCoverage(coverage?.archive);
  renderOtelCoverage(coverage?.otel);
  renderThermalCoverage(coverage?.thermal);
  renderAlertCoverage(coverage?.alerts);
  syncInfoServicesEmptyState();
  syncHistoryWindowAvailability(coverage);
}

// The three service lines hide themselves independently, so the empty state can
// only be decided after all three have run. Asked of the DOM rather than of the
// coverage payload, so it cannot disagree with what is actually on screen.
function syncInfoServicesEmptyState() {
  const anyShown = [
    elements.historyArchiveStatus,
    elements.historyOtelStatus,
    elements.historyThermalStatus,
  ].some((node) => node && !node.hidden);
  setHidden(elements.infoServicesUnavailable, anyShown);
}

function renderHistoryMarkers(markers) {
  state.historyMarkers = Array.isArray(markers) ? markers : [];
  if (!elements.historyMarkerList) return;
  if (state.historyMarkers.length === 0) {
    elements.historyMarkerList.replaceChildren();
    setHidden(elements.infoEventsEmpty, false);
    return;
  }
  setHidden(elements.infoEventsEmpty, true);
  elements.historyMarkerList.replaceChildren(
    ...state.historyMarkers.slice(-6).map((marker) => {
      const item = document.createElement("span");
      item.className = "history-marker";
      item.dataset.markerType = marker.markerType ?? "coverageGap";
      item.textContent = `${formatCoverageTime(marker.occurredAtMs)} ${marker.label ?? marker.markerType}`;
      return item;
    }),
  );
}

async function fetchHistoryCoverage({ force = false } = {}) {
  const nowMs = Date.now();
  if (
    !shouldFetchCoverage({
      lastFetchedAtMs: state.coverageFetchedAtMs,
      nowMs,
      inFlight: state.coverageInFlight,
      force,
    })
  ) {
    return state.historyCoverage;
  }
  state.coverageInFlight = true;
  try {
    const response = await fetch(apiPath("/api/history/coverage"), { cache: "no-store" });
    if (!response.ok) throw new Error(`History coverage failed with HTTP ${response.status}`);
    const coverage = await response.json();
    renderHistoryCoverage(coverage);
    return coverage;
  } catch {
    const coverage = { unavailable: true };
    renderHistoryCoverage({ unavailable: true });
    return coverage;
  } finally {
    state.coverageFetchedAtMs = Date.now();
    state.coverageInFlight = false;
  }
}

async function fetchHistoryPage({ sinceMs, untilMs, limit }) {
  const params = new URLSearchParams({
    limit: String(Math.min(MAX_HISTORY_PAGE_SIZE, Math.max(1, Math.floor(limit)))),
    since_ms: String(Math.floor(sinceMs)),
    until_ms: String(Math.floor(untilMs)),
  });
  const response = await fetch(apiPath(`/api/history?${params}`), {
    cache: "no-store",
  });
  if (!response.ok) return [];
  const body = await response.json();
  return Array.isArray(body.samples) ? body.samples : [];
}

async function fetchHistoryPoints({ sinceMs, untilMs, limit, source }) {
  const params = new URLSearchParams({
    limit: String(Math.min(MAX_HISTORY_PAGE_SIZE, Math.max(1, Math.floor(limit)))),
    since_ms: String(Math.floor(sinceMs)),
    until_ms: String(Math.floor(untilMs)),
    source: source ?? "auto",
  });
  const response = await fetch(apiPath(`/api/history/points?${params}`), {
    cache: "no-store",
  });
  if (!response.ok) throw new Error(`History points failed with HTTP ${response.status}`);
  const body = await response.json();
  return {
    points: Array.isArray(body.points) ? body.points : [],
    source: typeof body.source === "string" ? body.source : null,
    resolutionMs: Number.isFinite(Number(body.resolutionMs)) ? Number(body.resolutionMs) : null,
    available: body.available !== false,
  };
}

async function fetchHistoryMarkers({ sinceMs, untilMs }) {
  const params = new URLSearchParams({
    limit: "250",
    since_ms: String(Math.floor(sinceMs)),
    until_ms: String(Math.floor(untilMs)),
    expected_gap_ms: String(Math.max(60_000, state.pollMs * 4)),
  });
  const response = await fetch(apiPath(`/api/history/markers?${params}`), {
    cache: "no-store",
  });
  if (!response.ok) {
    renderHistoryMarkers([]);
    return [];
  }
  const body = await response.json();
  const markers = Array.isArray(body.markers) ? body.markers : [];
  renderHistoryMarkers(markers);
  return markers;
}

async function fetchHistoryWindow() {
  const fetchToken = state.historyFetchToken + 1;
  state.historyFetchToken = fetchToken;
  const windowConfig = historyWindowFor(state.historyWindowKey, state.historyCoverage);
  const untilMs = Date.now();
  const sinceMs = windowConfig.sinceMs ?? (windowConfig.durationMs == null ? 0 : untilMs - windowConfig.durationMs);
  const limit = Math.min(MAX_HISTORY_PAGE_SIZE, windowConfig.pageSize);
  let pageUntilMs = untilMs;
  const samples = [];

  try {
    await fetchHistoryMarkers({ sinceMs, untilMs });
    if (windowConfig.source !== "raw") {
      const historyResponse = await fetchHistoryPoints({ sinceMs, untilMs, limit, source: "auto" });
      if (state.historyFetchToken !== fetchToken) return;
      const emptyMessage =
        historyResponse.available === false && historyResponse.source === "archive"
          ? "Archive not available until 0.4.0"
          : null;
      hydrateHistoryPoints(historyResponse.points, {
        keepSelection: state.selectedAtMs !== null,
        source: historyResponse.source,
        resolutionMs: historyResponse.resolutionMs,
        emptyMessage,
      });
      return;
    }

    for (let page = 0; page < MAX_HISTORY_PAGE_COUNT; page += 1) {
      const pageSamples = await fetchHistoryPage({ sinceMs, untilMs: pageUntilMs, limit });
      if (state.historyFetchToken !== fetchToken) return;
      if (pageSamples.length === 0) break;

      samples.push(...pageSamples);
      const normalizedPage = normalizeHistorySamples(pageSamples, windowConfig.source);
      const oldestSample = normalizedPage[0];
      if (pageSamples.length < limit || !oldestSample || oldestSample.capturedAt <= sinceMs) break;
      pageUntilMs = oldestSample.capturedAt - 1;
    }

    hydrateHistory(samples, { keepSelection: state.selectedAtMs !== null, source: windowConfig.source });
  } catch {
    // Live polling still gives the dashboard useful data when history is unavailable.
  }
}

function setHistoryWindow(key, { fetch = true, persist = true } = {}) {
  const nextWindow = Object.hasOwn(HISTORY_WINDOWS, key) ? key : "live";
  if (historyWindowFor(nextWindow, state.historyCoverage).disabled) return;
  state.historyWindowKey = nextWindow;
  state.selectedAtMs = null;
  syncPressed(elements.historyWindowButtons, "historyWindow", nextWindow);
  setControlValue(elements.browserHistoryWindowSetting, nextWindow);
  if (persist) storeValue(STORAGE_KEYS.historyWindow, nextWindow);
  updateHistoryControls();
  if (fetch) {
    fetchHistoryWindow();
    void fetchHistoryCoverage({ force: true });
  }
}

function setPaused(paused) {
  state.paused = paused;
  if (elements.cockpitLivePill) elements.cockpitLivePill.dataset.paused = String(paused);
  setText(elements.cockpitLiveLabel, paused ? "Paused" : "Live");
  setText(elements.cockpitPauseButton, paused ? "Resume" : "Pause");
  if (paused) {
    setLiveStatus("", "Paused");
    elements.pauseButton.innerHTML = `
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <path d="M8 5v14l11-7z" />
      </svg>
      <span>Resume</span>
    `;
    elements.pauseButton.title = "Resume live polling";
  } else {
    setLiveStatus("live", "Live");
    elements.pauseButton.innerHTML = `
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <path d="M8 5v14" />
        <path d="M16 5v14" />
      </svg>
      <span>Pause</span>
    `;
    elements.pauseButton.title = "Pause live polling";
    fetchSnapshot();
  }
}

elements.refreshButton.addEventListener("click", () => {
  const wasPaused = state.paused;
  state.paused = false;
  fetchSnapshot().finally(() => {
    state.paused = wasPaused;
    if (wasPaused) setLiveStatus("", "Paused");
  });
});

elements.pauseButton.addEventListener("click", () => {
  setPaused(!state.paused);
});

for (const button of elements.themeButtons) {
  button.addEventListener("click", () => {
    applyTheme(button.dataset.themeOption);
  });
}

for (const button of elements.graphButtons) {
  button.addEventListener("click", () => {
    setGraphMode(button.dataset.graphMode);
  });
}

for (const button of elements.historyWindowButtons) {
  button.addEventListener("click", () => {
    setHistoryWindow(button.dataset.historyWindow);
  });
}

for (const tab of elements.settingsTabs) {
  tab.addEventListener("click", () => {
    selectSettingsTab(tab.dataset.settingsTab, { focus: true, userInitiated: true });
  });
  tab.addEventListener("focus", () => {
    selectSettingsTab(tab.dataset.settingsTab, { persist: state.pendingSettingsTab === null });
  });
  tab.addEventListener("keydown", (event) => {
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const available = availableSettingsTabs(state.metricsAvailable, state.thermalAvailable);
    selectSettingsTab(moveSettingsTab(state.activeSettingsTab, event.key, available), {
      focus: true,
      userInitiated: true,
    });
  });
}

// Secondary tabs and group help are delegated on the dialog rather than bound
// per button: the Metrics row is rebuilt whenever the registry is fetched, and
// per-button listeners would have to be rebound on every render (or leak).
elements.settingsDialog?.addEventListener("click", (event) => {
  const subTab = event.target.closest?.("[data-settings-subtab]");
  if (subTab) {
    selectSettingsSubTab(subTab.dataset.subtabParent, subTab.dataset.settingsSubtab, { focus: true });
    return;
  }
  const helpToggle = event.target.closest?.(".settings-help-toggle");
  if (helpToggle) toggleSettingsHelp(helpToggle);
});

elements.settingsDialog?.addEventListener("focusin", (event) => {
  const subTab = event.target.closest?.("[data-settings-subtab]");
  if (subTab) selectSettingsSubTab(subTab.dataset.subtabParent, subTab.dataset.settingsSubtab);
});

elements.settingsDialog?.addEventListener("keydown", (event) => {
  if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
  // Scoped to the focused row on purpose: with a primary tab focused this finds
  // nothing and returns without preventDefault, so the primary row keeps its own
  // handler and the arrows never cross between the two rows.
  const subTab = event.target.closest?.("[data-settings-subtab]");
  if (!subTab) return;
  event.preventDefault();
  const parent = subTab.dataset.subtabParent;
  const names = settingsSubTabsFor(parent).map((tab) => tab.dataset.settingsSubtab);
  const next = moveWithinTabRow(subTab.dataset.settingsSubtab, event.key, names);
  if (next !== null) selectSettingsSubTab(parent, next, { focus: true });
});

elements.settingsOpenButton?.addEventListener("click", () => {
  openSettingsDialog();
});

elements.closeSettingsButton?.addEventListener("click", () => {
  confirmSettingsDismissIfDirty();
});

elements.cancelSettingsButton?.addEventListener("click", () => {
  confirmSettingsDismissIfDirty();
});

elements.settingsDialog?.addEventListener("cancel", (event) => {
  event.preventDefault();
  confirmSettingsDismissIfDirty();
});

// A backdrop click dismisses -- but ONLY when the gesture also STARTED on the
// backdrop. `click` fires on the nearest common ancestor of the mousedown and
// mouseup targets, so a press inside the card that releases outside it reports
// the dialog itself as the target and used to dismiss. That lost work: dragging
// to select text in the Advanced document editor and releasing past the edge
// closed the dialog and discarded the edit.
let settingsPointerDownOnBackdrop = false;

elements.settingsDialog?.addEventListener("pointerdown", (event) => {
  settingsPointerDownOnBackdrop = event.target === elements.settingsDialog;
});

elements.settingsDialog?.addEventListener("click", (event) => {
  const startedOnBackdrop = settingsPointerDownOnBackdrop;
  settingsPointerDownOnBackdrop = false;
  if (startedOnBackdrop && event.target === elements.settingsDialog) confirmSettingsDismissIfDirty();
});

elements.browserThemeSetting?.addEventListener("change", () => {
  applyTheme(elements.browserThemeSetting.value);
  renderEffectiveSettings();
});

elements.browserLayoutSetting?.addEventListener("change", () => {
  applyLayout(elements.browserLayoutSetting.value);
  renderEffectiveSettings();
});

elements.browserAlertColumnsSetting?.addEventListener("change", () => {
  setAlertColumns(elements.browserAlertColumnsSetting.value);
});

elements.browserAlertSpeedSetting?.addEventListener("change", () => {
  setAlertSpeed(elements.browserAlertSpeedSetting.value);
});

elements.browserThermalRollSetting?.addEventListener("change", () => {
  setThermalRollSec(elements.browserThermalRollSetting.value);
});

elements.browserSecondaryRollSetting?.addEventListener("change", () => {
  setSecondaryRollSec(elements.browserSecondaryRollSetting.value);
});

elements.browserGraphSetting?.addEventListener("change", () => {
  setGraphMode(elements.browserGraphSetting.value);
  renderEffectiveSettings();
});

elements.browserHistoryWindowSetting?.addEventListener("change", () => {
  setHistoryWindow(elements.browserHistoryWindowSetting.value);
  renderEffectiveSettings();
});

elements.thresholdPreset?.addEventListener("change", () => {
  applyThresholdPreset(elements.thresholdPreset.value);
});

elements.resetSettingsButton?.addEventListener("click", () => {
  resetSettingsForm();
});

elements.restoreDefaultSettingsButton?.addEventListener("click", () => {
  restoreDefaultSettings();
});

// Health is fetched only on an explicit owner action. Never add this private
// endpoint to telemetry polling or persist its response in browser storage.
function packwatchKey(value) {
  if (typeof value !== "string") return "Unknown check";
  const local = /^local\/([A-Za-z0-9_.-]{1,48})$/u.exec(value);
  if (local) return `This agent / ${local[1]}`;
  const peer = /^peer\/([a-f0-9]{64})\/([A-Za-z0-9_.-]{1,48})$/u.exec(value);
  if (peer) return `Peer ${peer[1]} / ${peer[2]}`;
  const heartbeat = /^heartbeat\/([a-f0-9]{64})$/u.exec(value);
  if (heartbeat) return `Peer ${heartbeat[1]} / reachability`;
  return "Unknown check";
}

function packwatchReason(value) {
  return typeof value === "string" && /^[a-z0-9_]{1,64}$/u.test(value)
    ? value.replaceAll("_", " ")
    : "Reason unavailable";
}

function packwatchCount(value) {
  return Number.isSafeInteger(value) && value >= 0 ? String(value) : "—";
}

function packwatchTime(value) {
  if (!Number.isSafeInteger(value) || value <= 0) return "Time unavailable";
  const date = new Date(value * 1000);
  return Number.isFinite(date.getTime()) ? date.toLocaleString() : "Time unavailable";
}

function packwatchRow(title, status, detail) {
  const row = document.createElement("li");
  row.className = "packwatch-row";
  const heading = document.createElement("div");
  heading.className = "packwatch-row-heading";
  const name = document.createElement("strong");
  name.textContent = title;
  const badge = document.createElement("span");
  badge.className = "packwatch-state";
  badge.dataset.state = status;
  badge.textContent = status;
  const description = document.createElement("p");
  description.textContent = detail;
  heading.append(name, badge);
  row.append(heading, description);
  return row;
}

function renderPackwatch(snapshot) {
  // Bounds protect both the settings dialog and assistive technology from a
  // large retained history. The summary always names omitted records.
  const maxChecks = 128;
  const maxHistory = 40;
  const configuration = snapshot.configuration;
  const profiles = new Map([["monitor", "Monitor"], ["watchdog-only", "Watchdog only"], ["combined", "Combined"]]);
  const profile = profiles.get(configuration.profile) ?? "Unknown profile";
  const running = snapshot.running === true;
  const peers = Array.isArray(snapshot.peers) ? snapshot.peers.length : 0;
  setText(elements.packwatchSummary, `${profile} · ${running ? "Running" : "Stopped"} · ${peers} paired peers`);
  const empty = !running && !peers && configuration.profile === "monitor" &&
    !configuration.checks?.length && !configuration.mesh_enabled && !configuration.alerts;
  const policy = empty || configuration.interval_seconds === undefined
    ? "No PackWatch policy is configured. Add checks with tinytop packwatch."
    : `Every ${packwatchCount(configuration.interval_seconds)}s · Timeout ${packwatchCount(configuration.timeout_seconds)}s · Open after ${packwatchCount(configuration.failures)} failures · Recover after ${packwatchCount(configuration.recoveries)} successes · Alerts ${configuration.alerts === true ? "on" : "off"} · Mesh ${configuration.mesh_enabled === true ? "on" : "off"}`;
  const zone = (label) => typeof label === "string" && /^[a-zA-Z0-9_.-]{1,48}$/u.test(label) ? label : "unassigned";
  const peerZones = new Map((Array.isArray(snapshot.peers) ? snapshot.peers : []).slice(0, 32)
    .filter((p) => p && typeof p.id === "string").map((p) => [p.id, zone(p.failure_zone)]));
  const localZone = zone(configuration.failure_zone);
  const sharedZone = localZone !== "unassigned" && [...peerZones.values()].includes(localZone);
  const coverage = { windows: "Windows · Check sign-in coverage", linux: "Linux · Check user lingering and WSL startup", macos: "macOS · Check login coverage" };
  const platform = Object.hasOwn(coverage, configuration.platform) ? coverage[configuration.platform] : "";
  setText(elements.packwatchPolicy, empty ? policy : [policy, platform, "Local zone " + localZone,
    sharedZone ? "Observers on the same physical host can fail together" : ""].filter(Boolean).join(" · "));
  const states = Array.isArray(snapshot.states) ? snapshot.states : [];
  const checks = states.slice(0, maxChecks).filter((item) => item && typeof item === "object");
  setText(elements.packwatchChecksNote, states.length
    ? `${checks.length} of ${states.length} observations. Ages are measured at refresh; process presence is separate from application readiness.`
    : empty ? "No observations yet. PackWatch checks are off."
      : "No observations yet. Start the agent with a check or a paired peer to see results.");
  elements.packwatchChecks?.replaceChildren(...checks.map((item) => {
    const status = !running ? "stale" : ["healthy", "unhealthy", "unknown", "stale"].includes(item.state) ? item.state : "unknown";
    const remote = /^(?:peer|heartbeat)\/([a-f0-9]{64})(?:\/|$)/u.exec(item.key);
    const location = remote ? "Zone " + (peerZones.get(remote[1]) ?? "unassigned") + " · " : "";
    return packwatchRow(packwatchKey(item.key), status,
      `${location}${packwatchReason(item.reason)} · ${packwatchCount(item.age_seconds)}s old at refresh · ${packwatchTime(item.observed_at)} · Failures ${packwatchCount(item.consecutive_failures)} · Recoveries ${packwatchCount(item.consecutive_recoveries)}`);
  }));
  const incidents = (Array.isArray(snapshot.incidents) ? snapshot.incidents : [])
    .filter((item) => item && typeof item === "object");
  const open = incidents.filter((item) => item.state === "open");
  const recent = incidents.filter((item) => item.state !== "open");
  // Active incidents remain ahead of historical recoveries, ordered newest first.
  const newest = (a, b) => (Number(b.opened_at) || 0) - (Number(a.opened_at) || 0);
  const visible = [...open.sort(newest), ...recent.sort(newest)].slice(0, maxHistory);
  setText(elements.packwatchIncidentsNote, incidents.length
    ? `${open.length} open · Showing ${visible.length} of ${incidents.length} retained incidents.`
    : "No retained incidents.");
  elements.packwatchIncidents?.replaceChildren(...visible.map((item) => {
    const status = ["open", "recovered", "revoked"].includes(item.state) ? item.state : "unknown";
    const ending = item.state === "recovered"
      ? ` · Recovered ${packwatchTime(item.recovered_at)}: ${packwatchReason(item.recovery_reason)}` : "";
    const deliveries = (Array.isArray(item.notifications) ? item.notifications : []).slice(0, 2)
      .filter((n) => n && ["pending", "delivered", "failed", "suppressed"].includes(n.status))
      .map((n) => ` · Delivery ${packwatchCount(n.sequence)} ${n.status} (${packwatchCount(n.attempts)} attempts)`).join("");
    return packwatchRow(packwatchKey(item.key), status,
      `Opened ${packwatchTime(item.opened_at)}: ${packwatchReason(item.opening_reason)}${ending} · Transition ${packwatchCount(item.transition_sequence)}${deliveries}`);
  }));
  const transitions = (Array.isArray(snapshot.transitions) ? snapshot.transitions : [])
    .filter((item) => item && typeof item === "object")
    .sort((a, b) => (Number(b.observed_at) || 0) - (Number(a.observed_at) || 0));
  setText(elements.packwatchTransitionsNote, transitions.length
    ? `Showing ${Math.min(transitions.length, maxHistory)} of ${transitions.length} retained transitions.`
    : "No retained transitions.");
  elements.packwatchTransitions?.replaceChildren(...transitions.slice(0, maxHistory).map((item) => {
    const status = ["open", "opened", "opening", "recovered", "recovery", "revoked"].includes(item.transition) ? item.transition : "unknown";
    return packwatchRow(packwatchKey(item.key), status,
      `${packwatchTime(item.observed_at)} · ${packwatchReason(item.reason)} · Sequence ${packwatchCount(item.sequence)}`);
  }));
  const notifications = snapshot.notifications ?? {};
  const counts = ["pending", "delivered", "failed", "suppressed", "attempts"].map((key) => {
    const group = document.createElement("div");
    const label = document.createElement("dt");
    label.textContent = key.charAt(0).toUpperCase() + key.slice(1);
    const value = document.createElement("dd");
    value.textContent = packwatchCount(notifications[key]);
    group.append(label, value);
    return group;
  });
  elements.packwatchDelivery?.replaceChildren(...counts);
  setHidden(elements.packwatchContent, false);
  return empty ? undefined : configuration.interval_seconds;
}

let packwatchTimer;
let packwatchRequest;
let packwatchGeneration = 0;

function resetPackwatch() {
  packwatchGeneration++;
  packwatchRequest?.abort();
  packwatchRequest = undefined;
  clearInterval(packwatchTimer);
  setText(elements.packwatchAge, "Manual snapshot");
  setHidden(elements.packwatchWarning, true);
  setText(elements.packwatchStatus, "Refresh to load health. This snapshot does not update automatically.");
  elements.packwatchContent?.setAttribute("aria-busy", "false");
  if (elements.packwatchRefreshButton) elements.packwatchRefreshButton.disabled = false;
  for (const note of [elements.packwatchChecksNote, elements.packwatchIncidentsNote, elements.packwatchTransitionsNote]) setText(note, "");
  setHidden(elements.packwatchContent, true);
  for (const list of [elements.packwatchChecks, elements.packwatchIncidents, elements.packwatchTransitions, elements.packwatchDelivery]) list?.replaceChildren();
  setText(elements.packwatchSummary, "");
  setText(elements.packwatchPolicy, "");
}

function trackPackwatchAge(interval, start, wallStart) {
  const update = () => {
    const seconds = Math.floor(Math.max(performance.now() - start, Date.now() - wallStart) / 1000);
    setText(elements.packwatchAge, `Snapshot · ${seconds}s ago`);
    setHidden(elements.packwatchWarning, !(interval > 0 && seconds >= 2 * interval));
  };
  update();
  packwatchTimer = setInterval(update, 1000);
}

async function refreshPackwatch() {
  const button = elements.packwatchRefreshButton;
  if (!button || button.disabled) return;
  const hadFocus = document.activeElement === button;
  resetPackwatch();
  const generation = packwatchGeneration;
  packwatchRequest = new AbortController();
  button.disabled = true;
  elements.packwatchContent?.setAttribute("aria-busy", "true");
  setText(elements.packwatchStatus, "Loading private health status…");
  try {
    // Count network and parsing time, excluding time spent entering a token.
    let start = performance.now();
    let wallStart = Date.now();
    const response = await settingsFetch(apiPath("/api/packwatch"), {
      method: "GET", cache: "no-store", signal: packwatchRequest.signal,
    }, () => {
      start = performance.now();
      wallStart = Date.now();
    });
    if (generation !== packwatchGeneration) return;
    if (!response.ok) {
      const message = response.status === 404
        ? "PackWatch is unavailable on this daemon."
        : response.status === 401 || response.status === 403
          ? "PackWatch needs the settings token. Refresh to try again."
          : "Health status could not be loaded. Refresh to try again.";
      setText(elements.packwatchStatus, message);
      return;
    }
    const snapshot = await response.json();
    if (generation !== packwatchGeneration) return;
    if (!snapshot || typeof snapshot !== "object" || Array.isArray(snapshot) || !snapshot.configuration || typeof snapshot.configuration !== "object" || Array.isArray(snapshot.configuration)) {
      throw new Error("invalid_health_document");
    }
    const interval = renderPackwatch(snapshot);
    trackPackwatchAge(interval, start, wallStart);
    setText(elements.packwatchStatus, `Snapshot refreshed ${new Date(wallStart).toLocaleTimeString()}. Refresh again for current health.`);
  } catch {
    if (generation !== packwatchGeneration) return;
    // Error bodies may contain paths or targets. Only fixed local copy reaches
    // the page; a failed refresh also removes the previous private snapshot.
    setHidden(elements.packwatchContent, true);
    setText(elements.packwatchStatus, "Health status could not be loaded. Check the connection and refresh to try again.");
  } finally {
    if (generation === packwatchGeneration) {
      packwatchRequest = undefined;
      elements.packwatchContent?.setAttribute("aria-busy", "false");
      button.disabled = false;
      if (hadFocus && document.activeElement === document.body && !button.closest?.("[hidden]")) {
        button.focus({ preventScroll: true });
      }
    }
  }
}

elements.packwatchRefreshButton?.addEventListener("click", () => { void refreshPackwatch(); });

document.querySelector("#packwatch-shortcut")?.addEventListener("click", () => {
  selectSettingsTab("general", { userInitiated: true });
  selectSettingsSubTab("general", "thresholds");
  document.querySelector("#packwatch-settings-group")?.scrollIntoView({ block: "start" });
  elements.packwatchRefreshButton?.focus({ preventScroll: true });
});

// A pending edit can leave just one control's height between header and footer.
// Center keyboard targets when the toolbar has switched to normal flow.
document.querySelector("#packwatch-settings-group")?.addEventListener("focusin", (event) => {
  if (window.matchMedia("(max-height: 500px)").matches) {
    event.target.scrollIntoView({ block: "center" });
  }
});

const settingsMore = document.querySelector("#settings-more-button");
const secondaryActions = document.querySelector("#settings-secondary-actions");
// Do not redirect focus on Tab. Collapse the overlay before it can cover
// the newly focused control, including when leaving via Shift+Tab.
document.addEventListener("focusin", (event) => {
  if (settingsMore?.getAttribute("aria-expanded") !== "true") return;
  if (settingsMore.contains(event.target) || secondaryActions?.contains(event.target)) return;
  settingsMore.setAttribute("aria-expanded", "false");
});
window.matchMedia?.("(max-width: 880px)").addEventListener("change", () => {
  settingsMore?.setAttribute("aria-expanded", "false");
});
settingsMore?.addEventListener("click", () => {
  settingsMore.setAttribute("aria-expanded", String(settingsMore.getAttribute("aria-expanded") !== "true"));
});
elements.settingsDialog?.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && settingsMore?.getAttribute("aria-expanded") === "true") {
    event.preventDefault();
    event.stopPropagation();
    settingsMore.setAttribute("aria-expanded", "false");
    settingsMore.focus();
  }
});
elements.settingsDialog?.addEventListener("click", (event) => {
  if (!settingsMore || settingsMore.contains(event.target)) return;
  if (settingsMore.getAttribute("aria-expanded") === "true") {
    if (event.target.closest("#settings-secondary-actions")) settingsMore.focus();
    settingsMore.setAttribute("aria-expanded", "false");
  }
});

elements.webhookTestButton?.addEventListener("click", async () => {
  const button = elements.webhookTestButton;
  if (button.disabled) return;
  button.disabled = true;
  setText(elements.webhookTestStatus, "Sending test alert…");
  setHidden(elements.webhookTestStatus, false);
  try {
    const response = await settingsFetch(apiPath("/api/alerts/test"), { method: "POST", cache: "no-store" });
    const body = await response.json().catch(() => ({}));
    if (response.ok && body.ok === true) {
      setText(elements.webhookTestStatus, `Test alert delivered (HTTP ${body.httpStatus}, ${body.durationMs} ms).`);
    } else {
      setText(elements.webhookTestStatus, `Test alert failed: ${body.error ?? `HTTP ${response.status}`}`);
    }
  } catch (error) {
    setText(elements.webhookTestStatus, `Test alert failed: ${error instanceof Error ? error.message : "request failed"}`);
  } finally {
    button.disabled = false;
  }
});

function syncExportDestinationVisibility() {
  if (!elements.exportSettingsGroup) return;
  const active = elements.daemonExportDestination?.value ?? "local";
  for (const field of elements.exportSettingsGroup.querySelectorAll("[data-export-dest]")) {
    setHidden(field, field.dataset.exportDest !== active);
  }
}

elements.daemonExportDestination?.addEventListener("change", () => {
  syncExportDestinationVisibility();
});

elements.daemonMode?.addEventListener("change", () => {
  const mode = elements.daemonMode.value;
  if (mode === "dashboard-only" || mode === "headless") {
    setCheckboxValue(elements.daemonInterfacesMcpEnabled, false);
    setCheckboxValue(elements.daemonInterfacesExternalApiEnabled, false);
  } else if (mode === "full" || mode === "api-only") {
    setCheckboxValue(elements.daemonInterfacesMcpEnabled, true);
    setCheckboxValue(elements.daemonInterfacesExternalApiEnabled, true);
  }
  markSettingsDirty();
});

elements.exportTestButton?.addEventListener("click", async () => {
  const button = elements.exportTestButton;
  if (button.disabled) return;
  button.disabled = true;
  setText(elements.exportTestStatus, "Running test export…");
  setHidden(elements.exportTestStatus, false);
  try {
    const response = await settingsFetch(apiPath("/api/export/test"), { method: "POST", cache: "no-store" });
    const body = await response.json().catch(() => ({}));
    if (response.ok && body.ok === true) {
      setText(
        elements.exportTestStatus,
        `Exported ${body.samples} sample(s) (${body.bytes} B, ${body.format}/${body.compression}) → [${body.destination}] ${body.location}`,
      );
    } else {
      setText(elements.exportTestStatus, `Export failed: ${body.error ?? `HTTP ${response.status}`}`);
    }
  } catch (error) {
    setText(elements.exportTestStatus, `Export failed: ${error instanceof Error ? error.message : "request failed"}`);
  } finally {
    button.disabled = false;
  }
});

elements.exportSettingsButton?.addEventListener("click", () => {
  void exportSettings();
});

elements.importSettingsButton?.addEventListener("click", () => {
  elements.importSettingsFile?.click();
});

elements.importSettingsFile?.addEventListener("change", async () => {
  const file = elements.importSettingsFile?.files?.[0];
  try {
    if (file) await importSettingsFile(file);
  } finally {
    if (elements.importSettingsFile) elements.importSettingsFile.value = "";
  }
});

elements.daemonL4Forever?.addEventListener("change", () => {
  if (!elements.daemonL4Forever.checked && numberControlValue(elements.daemonL4KeepDays, 0) === 0) {
    const minimumDays = elements.daemonL3Enabled?.checked
      ? numberControlValue(elements.daemonL3KeepDays, 90)
      : numberControlValue(elements.daemonL2KeepDays, 30);
    setControlValue(elements.daemonL4KeepDays, Math.max(730, minimumDays));
  }
});

elements.saveSettingsButton?.addEventListener("click", () => {
  saveDaemonSettings();
});

elements.advancedSettingsDocument?.addEventListener("input", () => {
  invalidateAdvancedDocumentValidation();
});

elements.validateAdvancedSettingsButton?.addEventListener("click", () => {
  validateAdvancedSettingsDocument();
});

elements.applyAdvancedSettingsButton?.addEventListener("click", () => {
  applyAdvancedSettingsDocument();
});

for (const control of settingsFormControls()) {
  if (control === elements.thresholdPreset) continue;
  control.addEventListener("input", markSettingsDirty);
  control.addEventListener("change", markSettingsDirty);
}

for (const input of elements.historySeriesInputs) {
  input.addEventListener("change", () => {
    const key = input.dataset.historySeries;
    if (!HISTORY_SERIES_KEYS.has(key)) return;
    if (input.checked) state.visibleSeries.add(key);
    else state.visibleSeries.delete(key);
    if (state.visibleSeries.size === 0) {
      state.visibleSeries.add(key);
      input.checked = true;
    }
    persistVisibleSeries();
    redrawCharts();
  });
}

elements.operatorDetailButton?.addEventListener("click", () => {
  openOperatorDetailDrawer();
});

elements.operatorStatus?.addEventListener("click", (event) => {
  if (event.target === elements.operatorDetailButton) return;
  openOperatorDetailDrawer();
});

elements.closeOperatorDetailButton?.addEventListener("click", () => {
  closeOperatorDetailDrawer();
});

elements.operatorDetailDialog?.addEventListener("cancel", (event) => {
  event.preventDefault();
  closeOperatorDetailDrawer();
});

elements.operatorDetailDialog?.addEventListener("click", (event) => {
  if (event.target === elements.operatorDetailDialog) closeOperatorDetailDrawer();
});

elements.filesystemShowSystem?.addEventListener("change", () => {
  state.filesystemShowSystem = Boolean(elements.filesystemShowSystem.checked);
  storeValue(STORAGE_KEYS.filesystemShowSystem, String(state.filesystemShowSystem));
  renderSelectedSample();
});

for (const button of elements.thermalModeButtons) {
  button.addEventListener("click", () => {
    const mode = button.dataset.thermalMode;
    if (!THERMAL_VIEW_MODES.has(mode)) return;
    state.thermalViewMode = mode;
    storeValue(STORAGE_KEYS.thermalViewMode, mode);
    renderThermals(state.renderedSensors, { record: false });
  });
}

for (const button of elements.thermalSortButtons) {
  button.addEventListener("click", () => {
    const sort = button.dataset.thermalSort;
    if (!THERMAL_SORT_MODES.has(sort)) return;
    state.thermalSortMode = sort;
    storeValue(STORAGE_KEYS.thermalSortMode, sort);
    renderThermals(state.renderedSensors, { record: false });
  });
}

elements.thermalCollapseButton?.addEventListener("click", () => {
  state.thermalCollapsed = !state.thermalCollapsed;
  storeValue(STORAGE_KEYS.thermalCollapsed, String(state.thermalCollapsed));
  renderThermals(state.renderedSensors, { record: false });
});

elements.thermalExpandButton?.addEventListener("click", () => {
  state.thermalShowAll = !state.thermalShowAll;
  renderThermals(state.renderedSensors, { record: false });
});

elements.thermalResetPeakButton?.addEventListener("click", () => {
  state.thermalSessionMax.clear();
  for (const sensor of state.renderedSensors) {
    if (isTemperatureSensor(sensor) && Number.isFinite(sensor.value)) {
      state.thermalSessionMax.set(sensorIdentityKey(sensor), sensor.value);
    }
  }
  renderThermals(state.renderedSensors, { record: false });
});

elements.thermalGroups?.addEventListener("click", (event) => {
  const toggle = event.target?.closest?.("[data-thermal-group-toggle]");
  if (!toggle) return;
  const key = toggle.dataset.thermalGroupToggle;
  if (!key) return;
  if (state.thermalExpandedGroups.has(key)) state.thermalExpandedGroups.delete(key);
  else state.thermalExpandedGroups.add(key);
  renderThermals(state.renderedSensors, { record: false });
});

elements.processSearch?.addEventListener("input", () => {
  state.processFilter = elements.processSearch.value;
  storeValue(STORAGE_KEYS.processFilter, state.processFilter);
  renderSelectedSample();
});

elements.processDensity?.addEventListener("change", () => {
  state.processDensity = PROCESS_DENSITIES.has(elements.processDensity.value) ? elements.processDensity.value : "comfortable";
  storeValue(STORAGE_KEYS.processDensity, state.processDensity);
  syncProcessControls();
});

for (const button of elements.processViewButtons) {
  button.addEventListener("click", () => {
    const view = button.dataset.processView;
    if (!PROCESS_VIEW_KEYS.has(view)) return;
    // `aria-disabled` keeps the button focusable; the notice it is described
    // by says why this capture has no by-memory list.
    if (button.getAttribute("aria-disabled") === "true") return;
    state.processView = view;
    // Choosing a list shows it in its own order; a column header then sorts
    // inside it.
    state.processSort = naturalProcessSort(view);
    storeValue(STORAGE_KEYS.processView, view);
    storeJson(STORAGE_KEYS.processSort, state.processSort);
    renderProcesses(state.renderedProcesses);
  });
}

for (const button of elements.processGroupButtons) {
  button.addEventListener("click", () => {
    const mode = button.dataset.processGroup;
    if (!PROCESS_GROUP_MODES.has(mode)) return;
    state.processGroupMode = mode;
    storeValue(STORAGE_KEYS.processGroupMode, mode);
    renderProcesses(state.renderedProcesses);
  });
}

for (const button of elements.processSortButtons) {
  button.addEventListener("click", () => {
    const key = button.dataset.processSort;
    if (!PROCESS_SORT_KEYS.has(key)) return;
    state.processSort = {
      key,
      direction: button.closest("th")?.getAttribute("aria-sort") === "descending" ? "asc" : "desc",
    };
    storeJson(STORAGE_KEYS.processSort, state.processSort);
    renderSelectedSample();
  });
}

elements.closeProcessDetailButton?.addEventListener("click", () => {
  if (elements.processDetailDialog?.open) elements.processDetailDialog.close();
  else elements.processDetailDialog?.removeAttribute("open");
});

elements.copyProcessCommandButton?.addEventListener("click", () => {
  copyProcessCommand();
});

elements.processDetailDialog?.addEventListener("cancel", (event) => {
  event.preventDefault();
  if (elements.processDetailDialog.open) elements.processDetailDialog.close();
});

elements.processDetailDialog?.addEventListener("click", (event) => {
  if (event.target === elements.processDetailDialog) elements.processDetailDialog.close();
});

elements.timelineRail?.addEventListener("pointerdown", handleTimelinePointer);
elements.timelineRail?.addEventListener("pointermove", handleTimelinePointer);
elements.timelineRail?.addEventListener("pointerup", (event) => {
  state.timelineDragging = false;
  elements.timelineRail?.releasePointerCapture?.(event.pointerId);
});
elements.timelineRail?.addEventListener("pointercancel", () => {
  state.timelineDragging = false;
});

for (const link of elements.sectionLinks) {
  link.addEventListener("click", () => {
    storeValue(STORAGE_KEYS.lastSection, link.dataset.sectionLink ?? "");
  });
}

elements.timelineRail?.addEventListener("keydown", (event) => {
  if (event.key === "ArrowLeft") {
    event.preventDefault();
    moveHistorySelection(-1);
  } else if (event.key === "ArrowRight") {
    event.preventDefault();
    moveHistorySelection(1);
  } else if (event.key === "Home") {
    event.preventDefault();
    selectHistoryPosition(0);
  } else if (event.key === "End") {
    event.preventDefault();
    returnToLiveHistory();
  }
});

elements.liveButton?.addEventListener("click", () => {
  returnToLiveHistory();
});

elements.clearSessionButton?.addEventListener("click", async () => {
  const accepted = await requestConfirmation({
    title: "Clear session history?",
    message:
      "This clears only the samples currently loaded in this browser tab. It does not delete the SQLite history database or change system data.",
    confirmLabel: "Clear session",
    tone: "danger",
  });
  if (accepted) clearSessionHistory();
});

elements.settingsTokenForm?.addEventListener("submit", (event) => {
  event.preventDefault();
  const token = elements.settingsTokenInput?.value.trim() ?? "";
  if (token) closeSettingsTokenDialog(token);
});

elements.settingsTokenCancelButton?.addEventListener("click", () => {
  closeSettingsTokenDialog("");
});

elements.settingsTokenDialog?.addEventListener("cancel", (event) => {
  event.preventDefault();
  closeSettingsTokenDialog("");
});

elements.confirmationCancelButton?.addEventListener("click", () => {
  closeConfirmationDialog(false);
});

elements.confirmationConfirmButton?.addEventListener("click", () => {
  closeConfirmationDialog(true);
});

elements.confirmationDialog?.addEventListener("cancel", (event) => {
  event.preventDefault();
  closeConfirmationDialog(false);
});

elements.confirmationDialog?.addEventListener("click", (event) => {
  if (event.target === elements.confirmationDialog) closeConfirmationDialog(false);
});

elements.historyChart?.addEventListener("keydown", (event) => {
  if (event.key === "ArrowLeft") {
    event.preventDefault();
    moveHistorySelection(-1);
  } else if (event.key === "ArrowRight") {
    event.preventDefault();
    moveHistorySelection(1);
  } else if (event.key === "Home") {
    event.preventDefault();
    selectHistoryPosition(0);
  } else if (event.key === "End") {
    event.preventDefault();
    returnToLiveHistory();
  }
});

function cockpitSvgEl(tag, attrs = {}) {
  const el = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
  return el;
}

function cockpitRingSvg(percent, color, className = "cockpit-mini-ring", strokeWidth = 5) {
  const r = 18;
  const c = 2 * Math.PI * r;
  const dash = (clampPercent(percent) / 100) * c;
  const svg = cockpitSvgEl("svg", { class: className, viewBox: "0 0 44 44", "aria-hidden": "true" });
  svg.append(
    cockpitSvgEl("circle", {
      cx: 22,
      cy: 22,
      r,
      fill: "none",
      stroke: "rgba(148, 163, 184, 0.16)",
      "stroke-width": strokeWidth,
    }),
    cockpitSvgEl("circle", {
      cx: 22,
      cy: 22,
      r,
      fill: "none",
      stroke: color,
      "stroke-width": strokeWidth,
      "stroke-linecap": "round",
      "stroke-dasharray": `${dash.toFixed(1)} ${c.toFixed(1)}`,
      transform: "rotate(-90 22 22)",
    }),
  );
  return svg;
}

function cockpitSparkSvg(values, color, height = 46) {
  const w = 180;
  const h = height;
  const arr = Array.isArray(values) && values.length > 1 ? values.slice(-48) : [0, 0];
  const pts = arr
    .map((v, i) => {
      const x = (i / Math.max(1, arr.length - 1)) * w;
      const y = h - 3 - (clampPercent(v) / 100) * (h - 6);
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");
  const svg = cockpitSvgEl("svg", {
    class: "cockpit-kpi-spark",
    viewBox: `0 0 ${w} ${h}`,
    preserveAspectRatio: "none",
    "aria-hidden": "true",
  });
  svg.append(
    cockpitSvgEl("line", { x1: 0, y1: h * 0.5, x2: w, y2: h * 0.5, stroke: "rgba(148, 163, 184, 0.12)", "stroke-dasharray": "3 3" }),
    cockpitSvgEl("polygon", { points: `0,${h} ${pts} ${w},${h}`, fill: color, "fill-opacity": "0.18" }),
    cockpitSvgEl("polyline", { points: pts, fill: "none", stroke: color, "stroke-width": "2", "stroke-linejoin": "round" }),
  );
  return svg;
}

function cockpitHistorySvg() {
  const w = 620;
  const h = 180;
  const padT = 6;
  const padB = 6;
  const ch = h - padT - padB;
  const svg = cockpitSvgEl("svg", {
    class: "cockpit-chart-svg",
    viewBox: `0 0 ${w} ${h}`,
    preserveAspectRatio: "none",
    role: "img",
    "aria-label": "Live system telemetry history",
  });
  for (const pct of [0, 25, 50, 75, 100]) {
    const y = padT + ch - (pct / 100) * ch;
    svg.append(
      cockpitSvgEl("line", {
        x1: 0,
        y1: y,
        x2: w,
        y2: y,
        stroke: "rgba(148, 163, 184, 0.14)",
        "vector-effect": "non-scaling-stroke",
        ...(pct === 75 ? { "stroke-dasharray": "4 3" } : {}),
      }),
    );
  }
  const seriesDefs = [
    ["cpu", "var(--chart-cpu)", ""],
    ["ram", "var(--chart-ram)", ""],
    ["load", "var(--chart-load)", "4 3"],
    ["swap", "var(--chart-swap)", ""],
  ];
  for (const [key, color, dash] of seriesDefs) {
    const arr = (state.history[key] ?? []).slice(-60);
    if (arr.length < 2) continue;
    const pts = arr
      .map((v, i) => {
        const x = (i / (arr.length - 1)) * w;
        const y = padT + ch - (clampPercent(v) / 100) * ch;
        return `${x.toFixed(1)},${y.toFixed(1)}`;
      })
      .join(" ");
    if (key === "cpu") {
      svg.append(
        cockpitSvgEl("polygon", {
          points: `0,${padT + ch} ${pts} ${w},${padT + ch}`,
          fill: color,
          "fill-opacity": "0.09",
        }),
      );
    }
    svg.append(
      cockpitSvgEl("polyline", {
        points: pts,
        fill: "none",
        stroke: color,
        "stroke-width": key === "cpu" ? "2.2" : "1.6",
        "vector-effect": "non-scaling-stroke",
        ...(dash ? { "stroke-dasharray": dash } : {}),
        "stroke-linejoin": "round",
      }),
    );
  }
  const stage = document.createElement("div");
  stage.className = "cockpit-chart-stage";
  const yaxis = document.createElement("div");
  yaxis.className = "cockpit-chart-yaxis";
  for (const label of ["100%", "75%", "50%", "25%", "0%"]) {
    const s = document.createElement("span");
    s.textContent = label;
    yaxis.append(s);
  }
  stage.append(yaxis, svg);
  return stage;
}

function cockpitTempColor(tier) {
  if (tier === "critical") return "var(--red)";
  if (tier === "hot") return "#fb923c";
  if (tier === "warm") return "var(--amber)";
  return "var(--cyan)";
}

function drillDownFromCockpit(sectionKey) {
  applyLayout("standard");
  const targetIdMap = {
    overview: "overview",
    gpu: "gpu-panel",
    thermals: "thermal-panel",
    history: "history",
    filesystem: "filesystem",
    pressure: "pressure",
    processes: "processes",
  };
  const target = document.getElementById(targetIdMap[sectionKey] ?? "overview");
  target?.scrollIntoView?.({ behavior: "smooth", block: "start" });
}

function buildCockpitCardHead(titleText, drillSection, rightEl) {
  const head = document.createElement("div");
  head.className = "cockpit-card-head";
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "cockpit-card-title";
  btn.dataset.cockpitDrill = drillSection;
  btn.textContent = `${titleText} ↗`;
  head.append(btn);
  if (rightEl) head.append(rightEl);
  return head;
}

// Keep the layout query identical to the mobile CSS breakpoint, including landscape phones.
const COCKPIT_MOBILE_QUERY = "(max-width: 760px), (max-width: 1120px) and (max-height: 600px) and (pointer: coarse)";
let cockpitTouchActive = false;
let cockpitResizePending = false;
const COCKPIT_SWIPE_MIN_PX = 44;
const COCKPIT_SWIPE_AXIS_RATIO = 1.5;
function cockpitIsMobile() {
  return window.matchMedia(COCKPIT_MOBILE_QUERY).matches;
}
function cockpitViewportWidth() {
  return cockpitIsMobile() ? Math.min(window.innerWidth, 760) : window.innerWidth;
}

function buildCockpitStatusCard(snapshot) {
  const staleMsg =
    elements.stalenessBanner && !elements.stalenessBanner.hidden ? elements.stalenessBanner.textContent?.trim() : "";
  const alerts = deriveStatusAlerts(snapshot, state.daemonSettings.thresholds, {
    thermalHistory: state.thermalHistory,
    staleMessage: staleMsg || undefined,
  });
  const cols = effectiveAlertColumns(state.alertColumns, cockpitViewportWidth());

  const card = document.createElement("section");
  card.className = "cockpit-card cockpit-status-card";
  card.id = "cockpit-status-card";
  card.onmouseenter = () => {
    state.cockpitAlertHover = window.matchMedia("(hover: hover)").matches;
  };
  card.onmouseleave = () => {
    state.cockpitAlertHover = false;
  };

  const colSeg = document.createElement("div");
  colSeg.className = "cockpit-seg";
  colSeg.title = "Preferred alert columns (auto-scales on narrow windows)";
  for (const n of [1, 2, 3]) {
    const b = document.createElement("button");
    b.type = "button";
    b.dataset.cockpitAlertCols = String(n);
    b.setAttribute("aria-pressed", String(state.alertColumns === n));
    b.textContent = `${n}c`;
    colSeg.append(b);
  }

  if (alerts.length === 0) {
    card.dataset.severity = "ok";
    const top = document.createElement("div");
    top.className = "cockpit-status-top";
    const kicker = document.createElement("div");
    kicker.className = "cockpit-status-kicker";
    const badge = document.createElement("span");
    badge.className = "cockpit-sev-badge";
    badge.textContent = "✓ ALL GOOD";
    const lbl = document.createElement("span");
    lbl.textContent = "System Status";
    lbl.style.color = "var(--green)";
    kicker.append(badge, lbl);
    top.append(kicker, colSeg);

    const sensors = displaySensors(snapshot).filter(isTemperatureSensor);
    const tSummary = summarizeSensors(sensors);
    const rootFs = snapshot ? rootFilesystem(snapshot.filesystems) : null;
    const lagText =
      typeof state.samplerHealth?.lagMs === "number" ? `Lag ${Math.round(state.samplerHealth.lagMs)}ms` : "Live";

    const okTiles = [
      {
        tag: "✓ ALL GOOD",
        title: "All Systems Nominal",
        detail: `0 critical · 0 warnings · ${lagText}`,
        metric: "OK",
        target: "overview",
      },
      {
        tag: "COMPUTE & RAM",
        title: "Headroom Healthy",
        detail: snapshot
          ? `CPU ${formatPercent(snapshot.cpu.usagePercent)} · RAM ${formatPercent(snapshot.memory.usedPercent)} · Load ${snapshot.load.one.toFixed(2)}`
          : "Waiting for sample",
        metric: snapshot ? formatPercent(snapshot.cpu.usagePercent) : "—",
        target: "history",
      },
      {
        tag: "THERMALS & DISK",
        title:
          sensors.length > 0
            ? `${sensors.length} temperature ${sensors.length === 1 ? "sensor" : "sensors"}`
            : rootFs
              ? `Root FS ${formatPercent(rootFs.usedPercent)} Used`
              : "Storage Nominal",
        detail: tSummary.peak
          ? `Peak ${tSummary.peak.label || tSummary.peak.id} ${formatSensorValue(tSummary.peak.value)}${rootFs ? ` · Root ${formatPercent(rootFs.usedPercent)}` : ""}`
          : rootFs
            ? `${rootFs.mount} on ${rootFs.filesystem}`
            : "All tracked metrics below warning",
        metric: tSummary.peak ? `${Math.round(tSummary.peak.value)}°C` : rootFs ? formatPercent(rootFs.usedPercent) : "OK",
        target: sensors.length > 0 ? "thermals" : "filesystem",
      },
    ].slice(0, cols);

    const grid = document.createElement("div");
    grid.className = "cockpit-alert-grid";
    grid.dataset.cols = String(okTiles.length);
    for (const tile of okTiles) {
      const el = document.createElement("button");
      el.type = "button";
      el.className = "cockpit-alert-tile";
      el.dataset.sev = "ok";
      el.dataset.cockpitDrill = tile.target;
      const copy = document.createElement("div");
      copy.className = "cockpit-alert-copy";
      const tag = document.createElement("div");
      tag.className = "cockpit-alert-tag";
      tag.textContent = tile.tag;
      const title = document.createElement("div");
      title.className = "cockpit-alert-title";
      title.textContent = tile.title;
      const detail = document.createElement("div");
      detail.className = "cockpit-alert-detail";
      detail.textContent = tile.detail;
      copy.append(tag, title, detail);
      const metric = document.createElement("div");
      metric.className = "cockpit-alert-metric";
      metric.textContent = tile.metric;
      el.append(copy, metric);
      grid.append(el);
    }

    card.append(top, grid);
    return card;
  }

  const pages = paginateStatusAlerts(alerts, cols, state.alertSpeed);
  state.cockpitAlertPage = state.cockpitAlertPage % pages.length;
  const page = pages[state.cockpitAlertPage];
  card.dataset.severity = page.severity;

  const critN = alerts.filter((a) => a.sev === "crit").length;
  const warnN = alerts.filter((a) => a.sev === "warn").length;
  const watchN = alerts.filter((a) => a.sev === "watch").length;
  const countsText = [
    critN ? `${critN} crit` : "",
    warnN ? `${warnN} warn` : "",
    watchN ? `${watchN} watch` : "",
  ]
    .filter(Boolean)
    .join(" · ");

  const top = document.createElement("div");
  top.className = "cockpit-status-top";
  const kicker = document.createElement("div");
  kicker.className = "cockpit-status-kicker";
  const badge = document.createElement("span");
  badge.className = "cockpit-sev-badge";
  const sevLabel = page.severity === "crit" ? "CRITICAL" : page.severity === "warn" ? "WARNING" : "WATCH";
  badge.textContent = page.dwellMs ? `${sevLabel} · ${Math.round(page.dwellMs / 1000)}s` : sevLabel;
  const aware = document.createElement("span");
  aware.textContent = "BE AWARE OF →";
  const sub = document.createElement("span");
  sub.className = "cockpit-card-sub";
  sub.textContent = `Page ${state.cockpitAlertPage + 1}/${pages.length} · ${countsText}`;
  kicker.append(badge, aware, sub);

  const ctrl = document.createElement("div");
  ctrl.className = "cockpit-car-ctrl";
  ctrl.append(colSeg);
  if (pages.length > 1) {
    for (const [label, attr, val, title] of [
      ["◀", "cockpitAlertNav", "-1", "Previous alert page"],
      [state.cockpitAlertPaused ? "▶" : "❚❚", "cockpitAlertPause", "1", state.cockpitAlertPaused ? "Resume rotation" : "Pause rotation"],
      ["▶", "cockpitAlertNav", "1", "Next alert page"],
    ]) {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "cockpit-car-btn";
      b.dataset[attr] = val;
      b.title = title;
      b.textContent = label;
      ctrl.append(b);
    }
  }
  top.append(kicker, ctrl);

  const grid = document.createElement("div");
  grid.className = "cockpit-alert-grid";
  grid.dataset.cols = String(Math.min(cols, page.items.length));
  for (const alert of page.items) {
    const el = document.createElement("button");
    el.type = "button";
    el.className = "cockpit-alert-tile";
    el.dataset.sev = alert.sev;
    el.dataset.cockpitDrill = alert.targetSection;
    const copy = document.createElement("div");
    copy.className = "cockpit-alert-copy";
    const tag = document.createElement("div");
    tag.className = "cockpit-alert-tag";
    tag.textContent = `${alert.sev.toUpperCase()} · ${alert.targetSection}`;
    const title = document.createElement("div");
    title.className = "cockpit-alert-title";
    title.textContent = alert.title;
    const detail = document.createElement("div");
    detail.className = "cockpit-alert-detail";
    detail.textContent = alert.detail;
    copy.append(tag, title, detail);
    const metric = document.createElement("div");
    metric.className = "cockpit-alert-metric";
    metric.textContent = alert.metric;
    el.append(copy, metric);
    grid.append(el);
  }

  const queue = document.createElement("div");
  queue.className = "cockpit-alert-queue";
  alerts.forEach((alert, idx) => {
    const pill = document.createElement("button");
    pill.type = "button";
    pill.className = "cockpit-q-pill";
    pill.dataset.sev = alert.sev;
    pill.dataset.inView = String(idx >= page.startIndex && idx <= page.endIndex);
    pill.dataset.cockpitAlertPick = String(idx);
    const dot = document.createElement("span");
    dot.className = "cockpit-q-dot";
    const txt = document.createElement("span");
    txt.textContent = alert.label;
    pill.append(dot, txt);
    queue.append(pill);
  });

  card.append(top, grid, queue);
  if (pages.length > 1 && page.dwellMs) {
    const bar = document.createElement("div");
    bar.className = "cockpit-car-bar";
    const fill = document.createElement("span");
    fill.id = "cockpit-alert-progress";
    fill.style.width = `${clampPercent((state.cockpitAlertElapsedMs / page.dwellMs) * 100).toFixed(1)}%`;
    bar.append(fill);
    card.append(bar);
  }
  return card;
}

function buildCockpitKpiCard(title, subText, valueText, detailText, percent, color, historyArr, big = false, drill = "overview") {
  const card = document.createElement("article");
  card.className = "cockpit-card cockpit-kpi-card";
  const top = document.createElement("div");
  top.className = "cockpit-kpi-top";
  const tBtn = document.createElement("button");
  tBtn.type = "button";
  tBtn.className = "cockpit-card-title";
  tBtn.dataset.cockpitDrill = drill;
  tBtn.textContent = title;
  const sm = document.createElement("small");
  sm.textContent = subText;
  top.append(tBtn, sm);

  const mid = document.createElement("div");
  mid.className = "cockpit-kpi-mid";

  const left = document.createElement("div");
  left.className = "cockpit-kpi-left";
  left.append(cockpitRingSvg(percent, color, big ? "cockpit-wb-ring" : "cockpit-mini-ring", big ? 4.5 : 5));
  const valCol = document.createElement("div");
  valCol.className = "cockpit-kpi-val-col";
  const val = document.createElement("div");
  val.className = big ? "cockpit-wb-val" : "cockpit-kpi-val";
  if (big) val.style.color = color;
  val.textContent = valueText;
  const det = document.createElement("div");
  det.className = "cockpit-kpi-det";
  det.textContent = detailText;
  valCol.append(val, det);
  left.append(valCol);

  const right = document.createElement("div");
  right.className = "cockpit-kpi-right";
  if (Array.isArray(historyArr) && historyArr.length > 1) {
    const recent = historyArr.slice(-48).filter((n) => Number.isFinite(n));
    right.append(cockpitSparkSvg(recent, color, big ? 58 : 46));
    if (recent.length > 0) {
      const meta = document.createElement("div");
      meta.className = "cockpit-kpi-spark-meta";
      const minEl = document.createElement("span");
      minEl.textContent = `min ${Math.round(Math.min(...recent))}%`;
      const maxEl = document.createElement("span");
      maxEl.textContent = `peak ${Math.round(Math.max(...recent))}%`;
      meta.append(minEl, maxEl);
      right.append(meta);
    }
  } else {
    const barTrack = document.createElement("div");
    barTrack.className = "cockpit-meter-track";
    const barFill = document.createElement("div");
    barFill.className = "cockpit-meter-fill";
    barFill.style.width = `${clampPercent(percent).toFixed(1)}%`;
    barFill.style.background = color;
    barTrack.append(barFill);
    const meta = document.createElement("div");
    meta.className = "cockpit-kpi-spark-meta";
    const curEl = document.createElement("span");
    curEl.textContent = "utilization";
    const pctEl = document.createElement("span");
    pctEl.textContent = `${Math.round(clampPercent(percent))}%`;
    meta.append(curEl, pctEl);
    right.append(barTrack, meta);
  }

  mid.append(left, right);
  card.append(top, mid);
  return card;
}

function buildCockpitHistoryCard(snapshot) {
  const card = document.createElement("article");
  card.className = "cockpit-card";
  const sub = document.createElement("span");
  sub.className = "cockpit-card-sub";
  sub.textContent = `${state.history.cpu.length} pts · ${state.historyWindowKey}`;
  card.append(buildCockpitCardHead("Live History", "history", sub));

  const wrap = document.createElement("div");
  wrap.className = "cockpit-chart-wrap";
  const legend = document.createElement("div");
  legend.className = "cockpit-chart-legend";
  const legendEntries = [
    ["CPU", "var(--chart-cpu)", snapshot ? formatPercent(snapshot.cpu.usagePercent) : "—"],
    ["RAM", "var(--chart-ram)", snapshot ? formatPercent(snapshot.memory.usedPercent) : "—"],
    ["SWAP", "var(--chart-swap)", snapshot ? formatPercent(snapshot.swap.usedPercent) : "—"],
    ["LOAD", "var(--chart-load)", snapshot ? formatPercent(loadPercent(snapshot)) : "—"],
  ];
  for (const [name, color, val] of legendEntries) {
    const item = document.createElement("span");
    item.className = "cockpit-leg-item";
    const sw = document.createElement("span");
    sw.className = "cockpit-leg-sw";
    sw.style.background = color;
    const txt = document.createElement("span");
    txt.textContent = `${name} ${val}`;
    item.append(sw, txt);
    legend.append(item);
  }
  wrap.append(legend, cockpitHistorySvg());
  card.append(wrap);
  return card;
}

function buildCockpitThermalCard(sensor) {
  const limits = sensorEffectiveLimits(sensor);
  const tier = sensorHeadroomTier(sensor);
  const headroom = sensorHeadroomC(sensor);
  const col = cockpitTempColor(tier);
  const pct = sensorScalePercent(sensor.value, sensor) ?? 0;
  const warnPct = sensorScalePercent(limits.warn, sensor) ?? 0;
  const critPct = sensorScalePercent(limits.crit, sensor) ?? 0;

  const el = document.createElement("div");
  el.className = "cockpit-t-card";
  el.style.setProperty("--t-col", col);

  const row = document.createElement("div");
  row.className = "cockpit-t-row";
  const name = document.createElement("span");
  name.className = "cockpit-t-name";
  name.textContent = sensor.label || sensor.id || "Sensor";
  const temp = document.createElement("span");
  temp.className = "cockpit-t-temp";
  temp.textContent = formatSensorValue(sensor.value);
  row.append(name, temp);

  const bar = document.createElement("div");
  bar.className = "cockpit-t-bar";
  const fill = document.createElement("div");
  fill.className = "cockpit-t-fill";
  fill.style.width = `${pct.toFixed(1)}%`;
  const wTick = document.createElement("span");
  wTick.className = "cockpit-t-tick";
  wTick.style.left = `${warnPct.toFixed(1)}%`;
  const cTick = document.createElement("span");
  cTick.className = "cockpit-t-tick";
  cTick.style.left = `${critPct.toFixed(1)}%`;
  cTick.style.background = "var(--red)";
  bar.append(fill, wTick, cTick);

  const foot = document.createElement("div");
  foot.className = "cockpit-t-foot";
  const sub = document.createElement("span");
  sub.textContent = classifySensorSubsystem(sensor);
  const left = document.createElement("span");
  left.textContent = headroom <= 0 ? "over crit" : `${Math.round(headroom)}° left`;
  foot.append(sub, left);

  el.append(row, bar, foot);
  return el;
}

function buildCockpitThermalsPanel(snapshot) {
  const card = document.createElement("article");
  card.className = "cockpit-card";
  card.id = "cockpit-thermals-card";
  card.onmouseenter = () => {
    state.cockpitThermalHover = window.matchMedia("(hover: hover)").matches;
  };
  card.onmouseleave = () => {
    state.cockpitThermalHover = false;
  };

  const readings = displaySensors(snapshot);
  const sensors = readings.filter(isTemperatureSensor);
  const fans = readings.filter((sensor) => formatFanValue(sensor) !== null);
  const slideIndex = state.cockpitThermalSlide % COCKPIT_THERMAL_SLIDES.length;
  const ctrl = document.createElement("div");
  ctrl.className = "cockpit-car-ctrl";
  const prevBtn = document.createElement("button");
  prevBtn.type = "button";
  prevBtn.className = "cockpit-car-btn";
  prevBtn.dataset.cockpitThermalNav = "-1";
  prevBtn.textContent = "◀";
  const dots = document.createElement("span");
  dots.className = "cockpit-car-dots";
  COCKPIT_THERMAL_SLIDES.forEach((label, idx) => {
    const dot = document.createElement("button");
    dot.type = "button";
    dot.className = "cockpit-car-dot";
    dot.dataset.cockpitThermalPick = String(idx);
    dot.title = label;
    dot.setAttribute("aria-current", String(idx === slideIndex));
    dots.append(dot);
  });
  const nextBtn = document.createElement("button");
  nextBtn.type = "button";
  nextBtn.className = "cockpit-car-btn";
  nextBtn.dataset.cockpitThermalNav = "1";
  nextBtn.textContent = "▶";
  ctrl.append(prevBtn, dots, nextBtn);

  const fanOnly = sensors.length === 0;
  const title = fanOnly ? "Fans and PWM" : `Thermals · ${COCKPIT_THERMAL_SLIDES[slideIndex]}`;
  card.append(buildCockpitCardHead(title, "thermals", fanOnly ? null : ctrl));
  if (fanOnly) {
    const grid = document.createElement("div");
    grid.className = "cockpit-thermal-grid cockpit-fans";
    grid.append(...fans.map(buildFanCard));
    card.append(grid);
    return card;
  }

  const ordered = sortSensorsForView(sensors, state.thermalSortMode);
  if (slideIndex === 1) {
    const coreSensors = ordered.filter((s) => isCoreLikeSensor(s));
    const heatList = (coreSensors.length >= 4 ? coreSensors : ordered).slice(0, 16);
    const strip = document.createElement("div");
    strip.className = "cockpit-heatmap";
    for (const s of heatList) {
      const tier = sensorHeadroomTier(s);
      const cell = document.createElement("div");
      cell.className = "cockpit-hm-cell";
      cell.style.background =
        tier === "critical"
          ? "rgba(239, 68, 68, 0.32)"
          : tier === "hot"
            ? "rgba(251, 146, 60, 0.28)"
            : tier === "warm"
              ? "rgba(245, 158, 11, 0.22)"
              : "rgba(56, 189, 248, 0.16)";
      const sp = document.createElement("span");
      sp.textContent = shortCoreLabel(s.label || s.id || "");
      const st = document.createElement("strong");
      st.textContent = `${Math.round(s.value)}°`;
      cell.append(sp, st);
      strip.append(cell);
    }
    const grid = document.createElement("div");
    grid.className = "cockpit-thermal-grid";
    for (const s of ordered.slice(0, 4)) grid.append(buildCockpitThermalCard(s));
    card.append(strip, grid);
  } else if (slideIndex === 2) {
    const list = document.createElement("div");
    list.className = "cockpit-leds-list";
    for (const s of ordered.slice(0, 6)) {
      const tier = sensorHeadroomTier(s);
      const lit = Math.round(((sensorScalePercent(s.value, s) ?? 0) / 100) * 18);
      const row = document.createElement("div");
      row.className = "cockpit-led-row";
      const nm = document.createElement("span");
      nm.style.overflow = "hidden";
      nm.style.textOverflow = "ellipsis";
      nm.style.whiteSpace = "nowrap";
      nm.textContent = s.label || s.id || "Sensor";
      const bar = document.createElement("div");
      bar.className = "cockpit-led-bar";
      for (let i = 0; i < 18; i += 1) {
        const seg = document.createElement("span");
        seg.className = "cockpit-led-seg";
        if (i < lit) {
          seg.style.background = i >= 15 ? "var(--red)" : i >= 11 ? "#fb923c" : i >= 7 ? "var(--amber)" : "var(--cyan)";
        }
        bar.append(seg);
      }
      const val = document.createElement("strong");
      val.style.textAlign = "right";
      val.style.color = cockpitTempColor(tier);
      val.textContent = `${s.value.toFixed(1)}°`;
      row.append(nm, bar, val);
      list.append(row);
    }
    card.append(list);
  } else {
    const filtered =
      slideIndex === 3
        ? ordered.filter((s) => {
            const sub = classifySensorSubsystem(s);
            return sub !== "CPU / PMU" && sub !== "SoC / Die";
          })
        : ordered;
    const chosen = (filtered.length > 0 ? filtered : ordered).slice(0, 6);
    const grid = document.createElement("div");
    grid.className = "cockpit-thermal-grid";
    if (slideIndex === 3 && fans.length > 0) {
      grid.classList.add("cockpit-fans");
      grid.append(...fans.map(buildFanCard));
    }
    for (const s of chosen) grid.append(buildCockpitThermalCard(s));
    card.append(grid);
  }

  if (state.thermalRollSec > 0) {
    const bar = document.createElement("div");
    bar.className = "cockpit-car-bar";
    const fill = document.createElement("span");
    fill.id = "cockpit-thermal-progress";
    fill.style.width = `${clampPercent((state.cockpitThermalElapsedMs / (state.thermalRollSec * 1000)) * 100).toFixed(1)}%`;
    bar.append(fill);
    card.append(bar);
  }
  return card;
}

function buildCockpitProcessesCard(snapshot, maxRows = 6) {
  const card = document.createElement("article");
  card.className = "cockpit-card";
  const seg = document.createElement("div");
  seg.className = "cockpit-seg";
  for (const [k, lbl] of [
    ["cpu", "CPU"],
    ["ram", "RAM"],
    ["gpu", "GPU"],
  ]) {
    const b = document.createElement("button");
    b.type = "button";
    b.dataset.cockpitProcSort = k;
    b.setAttribute("aria-pressed", String(state.cockpitProcSort === k));
    b.textContent = lbl;
    seg.append(b);
  }
  card.append(buildCockpitCardHead("Top Processes", "processes", seg));

  const procs = Array.isArray(snapshot?.processes) ? [...snapshot.processes] : [];
  if (procs.length === 0) {
    const empty = document.createElement("div");
    empty.className = "cockpit-empty";
    empty.textContent = "Waiting for process sample…";
    card.append(empty);
    return card;
  }

  procs.sort((a, b) => {
    if (state.cockpitProcSort === "ram") return Number(b.rssBytes ?? 0) - Number(a.rssBytes ?? 0);
    if (state.cockpitProcSort === "gpu") return gpuPercentSortValue(b.gpuPercent) - gpuPercentSortValue(a.gpuPercent);
    return Number(b.cpuPercent ?? 0) - Number(a.cpuPercent ?? 0);
  });

  const showGpu = gpuColumnVisible(procs);
  const wrap = document.createElement("div");
  wrap.className = "cockpit-proc-wrap";
  const table = document.createElement("table");
  table.className = "cockpit-proc-table";
  const thead = document.createElement("thead");
  const hr = document.createElement("tr");
  for (const [label, cls, width] of [
    ["PID", "col-pid", "60px"],
    ["Command", "", ""],
    ["CPU", "num", "92px"],
    ["RSS", "num", "64px"],
    ...(showGpu ? [["GPU", "num", "46px"]] : []),
  ]) {
    const th = document.createElement("th");
    if (cls) th.className = cls;
    if (width) th.style.width = width;
    th.textContent = label;
    hr.append(th);
  }
  thead.append(hr);

  const tbody = document.createElement("tbody");
  for (const p of procs.slice(0, maxRows)) {
    const tr = document.createElement("tr");
    const tdPid = document.createElement("td");
    tdPid.className = "col-pid";
    tdPid.style.color = "var(--subtle)";
    tdPid.style.fontFamily = "ui-monospace, SFMono-Regular, Menlo, monospace";
    tdPid.textContent = String(p.pid);

    const tdCmd = document.createElement("td");
    const cmdText = p.command || p.name || "-";
    tdCmd.textContent = cmdText;
    tdCmd.title = cmdText;

    const tdCpu = document.createElement("td");
    tdCpu.className = "num";
    const cpuVal = Number(p.cpuPercent ?? 0);
    const bar = document.createElement("span");
    bar.className = "cockpit-proc-bar";
    const fill = document.createElement("span");
    fill.style.width = `${clampPercent(cpuVal / 1.5).toFixed(0)}%`;
    fill.style.background = cpuVal >= 80 ? "#fb923c" : "var(--green)";
    bar.append(fill);
    const cpuTxt = document.createElement("span");
    cpuTxt.textContent = `${cpuVal.toFixed(1)}%`;
    tdCpu.append(bar, cpuTxt);

    const tdRss = document.createElement("td");
    tdRss.className = "num";
    tdRss.style.color = "var(--muted)";
    tdRss.textContent = formatBytes(p.rssBytes ?? 0);

    tr.append(tdPid, tdCmd, tdCpu, tdRss);
    if (showGpu) {
      const tdGpu = document.createElement("td");
      tdGpu.className = "num";
      tdGpu.textContent = formatGpuPercent(p.gpuPercent);
      tr.append(tdGpu);
    }
    tbody.append(tr);
  }
  table.append(thead, tbody);
  wrap.append(table);
  card.append(wrap);
  return card;
}

function buildCockpitSecondaryCard(snapshot) {
  const card = document.createElement("article");
  card.className = "cockpit-card";
  card.id = "cockpit-secondary-card";
  card.onmouseenter = () => {
    state.cockpitSecondaryHover = window.matchMedia("(hover: hover)").matches;
  };
  card.onmouseleave = () => {
    state.cockpitSecondaryHover = false;
  };

  const slideIndex = state.cockpitSecondarySlide % COCKPIT_SECONDARY_SLIDES.length;
  const ctrl = document.createElement("div");
  ctrl.className = "cockpit-car-ctrl";
  const prevBtn = document.createElement("button");
  prevBtn.type = "button";
  prevBtn.className = "cockpit-car-btn";
  prevBtn.dataset.cockpitSecNav = "-1";
  prevBtn.textContent = "◀";
  const dots = document.createElement("span");
  dots.className = "cockpit-car-dots";
  COCKPIT_SECONDARY_SLIDES.forEach((label, idx) => {
    const dot = document.createElement("button");
    dot.type = "button";
    dot.className = "cockpit-car-dot";
    dot.dataset.cockpitSecPick = String(idx);
    dot.title = label;
    dot.setAttribute("aria-current", String(idx === slideIndex));
    dots.append(dot);
  });
  const nextBtn = document.createElement("button");
  nextBtn.type = "button";
  nextBtn.className = "cockpit-car-btn";
  nextBtn.dataset.cockpitSecNav = "1";
  nextBtn.textContent = "▶";
  ctrl.append(prevBtn, dots, nextBtn);

  const drillTarget = slideIndex === 0 ? "filesystem" : slideIndex === 2 ? "pressure" : "overview";
  card.append(buildCockpitCardHead(COCKPIT_SECONDARY_SLIDES[slideIndex], drillTarget, ctrl));

  const stack = document.createElement("div");
  stack.className = "cockpit-meter-stack";

  if (slideIndex === 0) {
    const allFs = Array.isArray(snapshot?.filesystems) ? snapshot.filesystems : [];
    const { visible } = partitionFilesystems(allFs, state.filesystemShowSystem);
    const list = (visible.length > 0 ? visible : allFs).slice(0, 5);
    const fsWrap = document.createElement("div");
    fsWrap.className = "cockpit-fs-rows";
    if (list.length === 0) {
      const empty = document.createElement("div");
      empty.className = "cockpit-empty";
      empty.textContent = "No filesystems reported.";
      fsWrap.append(empty);
    } else {
      for (const fs of list) {
        const row = document.createElement("div");
        const top = document.createElement("div");
        top.className = "cockpit-meter-top";
        const left = document.createElement("strong");
        left.textContent = fs.mount;
        const right = document.createElement("span");
        right.style.color = "var(--muted)";
        const totalBytes = fs.sizeBytes ?? fs.totalBytes ?? 0;
        right.textContent = `${formatBytes(fs.usedBytes ?? 0)} / ${formatBytes(totalBytes)} · ${formatPercent(fs.usedPercent ?? 0)}`;
        top.append(left, right);
        const track = document.createElement("div");
        track.className = "cockpit-meter-track";
        const fill = document.createElement("div");
        fill.className = "cockpit-meter-fill";
        fill.style.width = `${clampPercent(fs.usedPercent ?? 0).toFixed(1)}%`;
        if ((fs.usedPercent ?? 0) >= state.daemonSettings.thresholds.diskWarn) {
          fill.style.background = "linear-gradient(90deg, var(--amber), var(--red))";
        }
        track.append(fill);
        row.append(top, track);
        fsWrap.append(row);
      }
    }
    stack.append(fsWrap);

    const io = describeIoSummary(snapshot);
    const psiCpu = formatPressureValue(snapshot ? pressureValue(snapshot, "cpu") : null);
    const psiMem = formatPressureValue(snapshot ? pressureValue(snapshot, "memory") : null);
    const psiIo = formatPressureValue(snapshot ? pressureValue(snapshot, "io") : null);
    const hasPsi = psiCpu !== "—" || psiMem !== "—" || psiIo !== "—";
    const foot = document.createElement("div");
    foot.className = "cockpit-secondary-foot";
    const footGrid = document.createElement("div");
    footGrid.className = "cockpit-stat-grid";
    const footItems = hasPsi
      ? [
          ["DISK I/O", io.diskValue],
          ["NET I/O", io.networkValue],
          ["PSI (C/M/I)", `${psiCpu} · ${psiMem} · ${psiIo}`],
        ]
      : [
          ["DISK I/O", io.diskValue],
          ["NET I/O", io.networkValue],
          ["THREADS", snapshot ? formatCount(snapshot.load.totalThreads) : "—"],
        ];
    for (const [k, v] of footItems) {
      const chip = document.createElement("div");
      chip.className = "cockpit-stat-chip";
      const s = document.createElement("span");
      s.textContent = k;
      const st = document.createElement("strong");
      st.textContent = v;
      chip.append(s, st);
      footGrid.append(chip);
    }
    foot.append(footGrid);
    stack.append(foot);
  } else if (slideIndex === 1) {
    const io = describeIoSummary(snapshot);
    const grid = document.createElement("div");
    grid.className = "cockpit-stat-grid";
    grid.style.gridTemplateColumns = "repeat(2, minmax(0, 1fr))";
    for (const [lbl, val, sub] of [
      ["DISK I/O", io.diskValue, io.diskDetail],
      ["NETWORK I/O", io.networkValue, io.networkDetail],
    ]) {
      const chip = document.createElement("div");
      chip.className = "cockpit-stat-chip";
      const s = document.createElement("span");
      s.textContent = lbl;
      const st = document.createElement("strong");
      st.textContent = val;
      const d = document.createElement("div");
      d.className = "cockpit-kpi-det";
      d.textContent = sub;
      chip.append(s, st, d);
      grid.append(chip);
    }
    stack.append(grid);
  } else {
    const psiCpu = formatPressureValue(snapshot ? pressureValue(snapshot, "cpu") : null);
    const psiMem = formatPressureValue(snapshot ? pressureValue(snapshot, "memory") : null);
    const psiIo = formatPressureValue(snapshot ? pressureValue(snapshot, "io") : null);
    const hasPsi = psiCpu !== "—" || psiMem !== "—" || psiIo !== "—";
    const row1 = document.createElement("div");
    row1.className = "cockpit-stat-grid";
    const items = hasPsi
      ? [
          ["PSI CPU", psiCpu],
          ["PSI MEM", psiMem],
          ["PSI I/O", psiIo],
        ]
      : [
          ["LOAD 1/5/15", snapshot ? `${snapshot.load.one.toFixed(1)} · ${snapshot.load.five.toFixed(1)} · ${snapshot.load.fifteen.toFixed(1)}` : "—"],
          ["THREADS", snapshot ? formatCount(snapshot.load.totalThreads) : "—"],
          ["UPTIME", snapshot ? formatUptime(snapshot.identity.uptimeSeconds) : "—"],
        ];
    for (const [k, v] of items) {
      const chip = document.createElement("div");
      chip.className = "cockpit-stat-chip";
      const s = document.createElement("span");
      s.textContent = k;
      const st = document.createElement("strong");
      st.textContent = v;
      chip.append(s, st);
      row1.append(chip);
    }
    stack.append(row1);
  }

  card.append(stack);
  if (state.secondaryRollSec > 0) {
    const bar = document.createElement("div");
    bar.className = "cockpit-car-bar";
    const fill = document.createElement("span");
    fill.id = "cockpit-secondary-progress";
    fill.style.width = `${clampPercent((state.cockpitSecondaryElapsedMs / (state.secondaryRollSec * 1000)) * 100).toFixed(1)}%`;
    bar.append(fill);
    card.append(bar);
  }
  return card;
}

function renderCockpit(snapshot) {
  // Keep the native touch target attached until the gesture ends.
  if (cockpitTouchActive) return;
  if (!elements.cockpitWorkspace || !isCockpitLayout(state.layout)) return;
  const sec = {
    ...DEFAULT_DAEMON_SETTINGS.enabledSections,
    ...(state.daemonSettings.enabledSections ?? {}),
  };

  if (snapshot) {
    setText(
      elements.cockpitHostMeta,
      `${snapshot.identity.hostname} · ${snapshot.identity.distro} · up ${formatUptime(snapshot.identity.uptimeSeconds)}`,
    );
    const io = describeIoSummary(snapshot);
    if (elements.cockpitIoChip) {
      const hasIo = io.diskValue !== "—" || io.networkValue !== "—";
      elements.cockpitIoChip.hidden = !hasIo;
      elements.cockpitIoChip.textContent = `DISK ${io.diskValue} · NET ${io.networkValue}`;
    }
  }
  if (state.versionMetadata?.version) {
    setText(elements.cockpitVersionTag, `v${state.versionMetadata.version}`);
  }

  const gpus = Array.isArray(snapshot?.gpus) ? snapshot.gpus : [];
  const sensors = displaySensors(snapshot);
  const primaryGpu = gpus[0] ?? null;
  const showGpu = sec.gpu !== false && primaryGpu !== null;
  const showStatus = sec.status !== false;
  const showOverview = sec.overview !== false;
  const showHistory = sec.history !== false;
  // Auto-collapse Thermals when the host reports zero thermal sensors (e.g. WSL/VMs)
  // so neighboring panels expand cleanly instead of leaving an empty placeholder box.
  const showThermals = sec.thermals !== false &&
    sensors.some((sensor) => isTemperatureSensor(sensor) || formatFanValue(sensor) !== null);
  const showProcesses = sec.processes !== false;
  const showSecondary = sec.filesystem !== false || sec.pressure !== false;

  const buildIoHealthCard = () => {
    const card = document.createElement("article");
    card.className = "cockpit-card";
    const io = describeIoSummary(snapshot);
    const sub = document.createElement("span");
    sub.className = "cockpit-card-sub";
    sub.textContent = snapshot ? `up ${formatUptime(snapshot.identity.uptimeSeconds)}` : "-";
    card.append(buildCockpitCardHead("I/O & Runtime Health", "pressure", sub));
    const stack = document.createElement("div");
    stack.className = "cockpit-meter-stack";
    const ioGrid = document.createElement("div");
    ioGrid.className = "cockpit-stat-grid";
    ioGrid.style.gridTemplateColumns = "repeat(2, minmax(0, 1fr))";
    for (const [lbl, val, det] of [
      ["DISK I/O", io.diskValue, io.diskDetail],
      ["NETWORK I/O", io.networkValue, io.networkDetail],
    ]) {
      const chip = document.createElement("div");
      chip.className = "cockpit-stat-chip";
      const s = document.createElement("span");
      s.textContent = lbl;
      const st = document.createElement("strong");
      st.textContent = val;
      const d = document.createElement("div");
      d.className = "cockpit-kpi-det";
      d.textContent = det;
      chip.append(s, st, d);
      ioGrid.append(chip);
    }
    const psiCpu = formatPressureValue(snapshot ? pressureValue(snapshot, "cpu") : null);
    const psiMem = formatPressureValue(snapshot ? pressureValue(snapshot, "memory") : null);
    const psiIo = formatPressureValue(snapshot ? pressureValue(snapshot, "io") : null);
    const hasPsi = psiCpu !== "—" || psiMem !== "—" || psiIo !== "—";
    const psiGrid = document.createElement("div");
    psiGrid.className = "cockpit-stat-grid";
    const stats = hasPsi
      ? [
          ["PSI CPU", psiCpu],
          ["PSI MEM", psiMem],
          ["PSI I/O", psiIo],
        ]
      : [
          ["LOAD 5/15M", snapshot ? `${snapshot.load.five.toFixed(1)} · ${snapshot.load.fifteen.toFixed(1)}` : "—"],
          ["THREADS", snapshot ? formatCount(snapshot.load.totalThreads) : "—"],
          ["RUNNABLE", snapshot ? formatCount(snapshot.load.runnable) : "—"],
        ];
    for (const [k, v] of stats) {
      const chip = document.createElement("div");
      chip.className = "cockpit-stat-chip";
      const s = document.createElement("span");
      s.textContent = k;
      const st = document.createElement("strong");
      st.textContent = v;
      chip.append(s, st);
      psiGrid.append(chip);
    }
    stack.append(ioGrid, psiGrid);
    card.append(stack);
    return card;
  };

  const makeKpiNodes = (big) => {
    const nodes = [];
    if (showOverview) {
      const cpu = snapshot?.cpu?.usagePercent ?? 0;
      const ram = snapshot?.memory?.usedPercent ?? 0;
      const swap = snapshot?.swap?.usedPercent ?? 0;
      const loadPct = snapshot ? loadPercent(snapshot) : 0;
      const ramFree = snapshot ? Math.max(0, (snapshot.memory.totalBytes ?? 0) - (snapshot.memory.usedBytes ?? 0)) : 0;
      const swapFree = snapshot ? Math.max(0, (snapshot.swap.totalBytes ?? 0) - (snapshot.swap.usedBytes ?? 0)) : 0;
      nodes.push(
        buildCockpitKpiCard(
          "CPU",
          snapshot ? `${snapshot.cpu.cores} cores` : "-",
          snapshot ? formatPercent(cpu) : "-",
          snapshot ? `Load ${snapshot.load.one.toFixed(2)} · ${formatCount(snapshot.load.runnable)} run` : "Waiting",
          cpu,
          "var(--chart-cpu)",
          state.history.cpu,
          big,
          "overview",
        ),
        buildCockpitKpiCard(
          "RAM",
          snapshot ? formatBytes(snapshot.memory.totalBytes) : "-",
          snapshot ? formatPercent(ram) : "-",
          snapshot ? `${formatBytes(snapshot.memory.usedBytes)} used · ${formatBytes(ramFree)} free` : "Waiting",
          ram,
          "var(--chart-ram)",
          state.history.ram,
          big,
          "overview",
        ),
        buildCockpitKpiCard(
          "SWAP",
          snapshot ? formatBytes(snapshot.swap.totalBytes) : "-",
          snapshot ? formatPercent(swap) : "-",
          snapshot ? `${formatBytes(snapshot.swap.usedBytes)} used · ${formatBytes(swapFree)} free` : "Waiting",
          swap,
          "var(--chart-swap)",
          state.history.swap,
          big,
          "overview",
        ),
        buildCockpitKpiCard(
          "LOAD",
          snapshot ? `${snapshot.cpu.cores} cap` : "-",
          snapshot ? snapshot.load.one.toFixed(2) : "-",
          snapshot ? `5m ${snapshot.load.five.toFixed(1)} · 15m ${snapshot.load.fifteen.toFixed(1)} · ${formatPercent(loadPct)}` : "Waiting",
          loadPct,
          "var(--chart-load)",
          state.history.load,
          big,
          "overview",
        ),
      );
    }
    if (showGpu) {
      const gDesc = describeGpuAdapter(primaryGpu);
      const gBusy = Number.isFinite(Number(primaryGpu.busyPercent)) ? Number(primaryGpu.busyPercent) : 0;
      const gDetail = [gDesc.memory, gDesc.temperature].filter((v) => v && v !== "—").join(" · ") || gDesc.meta;
      nodes.push(
        buildCockpitKpiCard(
          "GPU",
          gDesc.name,
          gDesc.busy,
          gDetail,
          gBusy,
          "#fb923c",
          null,
          big,
          "gpu",
        ),
      );
    }
    return nodes;
  };

  const root = document.createElement("div");

  if (cockpitIsMobile()) {
    root.className = "cockpit-layout-mobile";
    if (showStatus) root.append(buildCockpitStatusCard(snapshot));
    const kpis = makeKpiNodes(false);
    if (kpis.length > 0) {
      const row = document.createElement("section");
      row.className = "cockpit-mobile-kpis";
      row.append(...kpis);
      root.append(row);
    }
    if (showThermals) root.append(buildCockpitThermalsPanel(snapshot));
    if (showHistory) root.append(buildCockpitHistoryCard(snapshot));
    if (showProcesses) root.append(buildCockpitProcessesCard(snapshot, 12));
    if (showSecondary) root.append(buildCockpitSecondaryCard(snapshot));
  } else if (state.layout === "mission") {
    root.className = "cockpit-layout-mission";
    if (showStatus) root.append(buildCockpitStatusCard(snapshot));

    const leftCards = [];
    if (showOverview) {
      const card = document.createElement("article");
      card.className = "cockpit-card";
      const cpuVal = snapshot?.cpu?.usagePercent ?? 0;
      const ramVal = snapshot?.memory?.usedPercent ?? 0;
      const swapVal = snapshot?.swap?.usedPercent ?? 0;
      const loadPct = snapshot ? loadPercent(snapshot) : 0;
      const sub = document.createElement("span");
      sub.className = "cockpit-card-sub";
      sub.textContent = snapshot ? `${snapshot.cpu.cores} cores` : "-";
      card.append(buildCockpitCardHead("Compute & Memory", "overview", sub));
      const stack = document.createElement("div");
      stack.className = "cockpit-meter-stack";
      for (const [label, text, pct, color, hist] of [
        ["CPU", snapshot ? formatPercent(cpuVal) : "-", cpuVal, "var(--chart-cpu)", state.history.cpu],
        ["RAM", snapshot ? `${formatPercent(ramVal)} (${formatBytes(snapshot.memory.usedBytes)})` : "-", ramVal, "var(--chart-ram)", state.history.ram],
        ["SWAP", snapshot ? `${formatPercent(swapVal)} (${formatBytes(snapshot.swap.usedBytes)})` : "-", swapVal, "var(--chart-swap)", state.history.swap],
        ["LOAD", snapshot ? `${snapshot.load.one.toFixed(2)} (${formatPercent(loadPct)})` : "-", loadPct, "var(--chart-load)", state.history.load],
      ]) {
        const row = document.createElement("div");
        const top = document.createElement("div");
        top.className = "cockpit-meter-top";
        const l = document.createElement("span");
        l.textContent = label;
        const r = document.createElement("strong");
        r.style.color = color;
        r.textContent = text;
        top.append(l, r);
        const track = document.createElement("div");
        track.className = "cockpit-meter-track";
        const fill = document.createElement("div");
        fill.className = "cockpit-meter-fill";
        fill.style.width = `${clampPercent(pct).toFixed(1)}%`;
        fill.style.background = color;
        track.append(fill);
        row.append(top, track);
        if (Array.isArray(hist) && hist.length > 1) {
          const spark = cockpitSparkSvg(hist, color);
          spark.style.marginTop = "4px";
          row.append(spark);
        }
        stack.append(row);
      }
      card.append(stack);
      leftCards.push(card);
    }
    if (showGpu) {
      const gDesc = describeGpuAdapter(primaryGpu);
      const gBusy = Number.isFinite(Number(primaryGpu.busyPercent)) ? Number(primaryGpu.busyPercent) : 0;
      const gDetail = [gDesc.memory, gDesc.temperature].filter((v) => v && v !== "—").join(" · ") || gDesc.meta;
      leftCards.push(
        buildCockpitKpiCard(
          "GPU",
          gDesc.name,
          gDesc.busy,
          gDetail,
          gBusy,
          "#fb923c",
          null,
          false,
          "gpu",
        ),
      );
    }
    if (!showGpu || !showThermals) {
      leftCards.push(buildIoHealthCard());
    }

    const centerCards = [];
    if (showHistory) centerCards.push(buildCockpitHistoryCard(snapshot));
    if (showProcesses) centerCards.push(buildCockpitProcessesCard(snapshot, 14));

    const rightCards = [];
    if (showThermals) rightCards.push(buildCockpitThermalsPanel(snapshot));
    if (showSecondary) rightCards.push(buildCockpitSecondaryCard(snapshot));
    if (!showThermals && showSecondary && leftCards.length > 1) {
      // Balance columns cleanly when no thermal sensors exist: move I/O & Health into right column.
      rightCards.unshift(leftCards.pop());
    }

    const columns = [leftCards, centerCards, rightCards].filter((col) => col.length > 0);
    if (columns.length > 0) {
      const grid = document.createElement("div");
      grid.className = "cockpit-mission-grid";
      grid.dataset.cols = String(columns.length);
      for (const colCards of columns) {
        const col = document.createElement("div");
        col.className = "cockpit-mission-col";
        col.append(...colCards);
        grid.append(col);
      }
      root.append(grid);
    }
  } else if (state.layout === "wallboard") {
    root.className = "cockpit-layout-wallboard";
    if (showStatus) root.append(buildCockpitStatusCard(snapshot));
    const kpiNodes = makeKpiNodes(true);
    if (kpiNodes.length > 0) {
      const band = document.createElement("section");
      band.className = "cockpit-wb-kpis";
      band.append(...kpiNodes);
      root.append(band);
    }
    const lower = [];
    if (showHistory) lower.push(buildCockpitHistoryCard(snapshot));
    if (showThermals) lower.push(buildCockpitThermalsPanel(snapshot));
    if (showProcesses) lower.push(buildCockpitProcessesCard(snapshot, 16));
    if (!showThermals && showSecondary) lower.push(buildCockpitSecondaryCard(snapshot));
    else if (!showProcesses && showSecondary) lower.push(buildCockpitSecondaryCard(snapshot));
    if (lower.length > 0) {
      const row = document.createElement("section");
      row.className = "cockpit-wb-lower";
      row.dataset.cols = String(lower.length);
      row.append(...lower);
      root.append(row);
    }
  } else {
    root.className = "cockpit-layout-bento";
    if (showStatus) root.append(buildCockpitStatusCard(snapshot));
    const kpiNodes = makeKpiNodes(false);
    if (kpiNodes.length > 0) {
      const row = document.createElement("section");
      row.className = "cockpit-kpi-row";
      row.append(...kpiNodes);
      root.append(row);
    }
    const mid = [];
    if (showHistory) mid.push(buildCockpitHistoryCard(snapshot));
    if (showThermals) mid.push(buildCockpitThermalsPanel(snapshot));
    if (mid.length > 0) {
      const row = document.createElement("section");
      row.className = "cockpit-mid-row";
      row.dataset.cols = String(mid.length);
      row.append(...mid);
      root.append(row);
    }
    const bot = [];
    if (showProcesses) bot.push(buildCockpitProcessesCard(snapshot, 12));
    if (showSecondary) bot.push(buildCockpitSecondaryCard(snapshot));
    if (bot.length > 0) {
      const row = document.createElement("section");
      row.className = "cockpit-bot-row";
      row.dataset.cols = String(bot.length);
      row.append(...bot);
      root.append(row);
    }
  }

  elements.cockpitWorkspace.replaceChildren(root);
}

function tickCockpitCarousels() {
  if (!isCockpitLayout(state.layout) || cockpitTouchActive) return;
  const staleMsg =
    elements.stalenessBanner && !elements.stalenessBanner.hidden ? elements.stalenessBanner.textContent?.trim() : "";
  const alerts = deriveStatusAlerts(state.lastSnapshot, state.daemonSettings.thresholds, {
    thermalHistory: state.thermalHistory,
    staleMessage: staleMsg || undefined,
  });
  const cols = effectiveAlertColumns(state.alertColumns, cockpitViewportWidth());
  const pages = paginateStatusAlerts(alerts, cols, state.alertSpeed);

  if (pages.length > 1 && state.alertSpeed !== "manual" && !state.cockpitAlertPaused && !state.cockpitAlertHover) {
    const page = pages[state.cockpitAlertPage % pages.length];
    if (page?.dwellMs) {
      state.cockpitAlertElapsedMs += 100;
      const bar = document.getElementById("cockpit-alert-progress");
      if (bar) bar.style.width = `${clampPercent((state.cockpitAlertElapsedMs / page.dwellMs) * 100).toFixed(1)}%`;
      if (state.cockpitAlertElapsedMs >= page.dwellMs) {
        state.cockpitAlertElapsedMs = 0;
        state.cockpitAlertPage = (state.cockpitAlertPage + 1) % pages.length;
        renderCockpit(state.lastSnapshot);
        return;
      }
    }
  }

  if (state.thermalRollSec > 0 && !state.cockpitThermalHover) {
    const dur = state.thermalRollSec * 1000;
    state.cockpitThermalElapsedMs += 100;
    const bar = document.getElementById("cockpit-thermal-progress");
    if (bar) bar.style.width = `${clampPercent((state.cockpitThermalElapsedMs / dur) * 100).toFixed(1)}%`;
    if (state.cockpitThermalElapsedMs >= dur) {
      state.cockpitThermalElapsedMs = 0;
      state.cockpitThermalSlide = (state.cockpitThermalSlide + 1) % COCKPIT_THERMAL_SLIDES.length;
      renderCockpit(state.lastSnapshot);
      return;
    }
  }

  if (state.secondaryRollSec > 0 && !state.cockpitSecondaryHover) {
    const dur = state.secondaryRollSec * 1000;
    state.cockpitSecondaryElapsedMs += 100;
    const bar = document.getElementById("cockpit-secondary-progress");
    if (bar) bar.style.width = `${clampPercent((state.cockpitSecondaryElapsedMs / dur) * 100).toFixed(1)}%`;
    if (state.cockpitSecondaryElapsedMs >= dur) {
      state.cockpitSecondaryElapsedMs = 0;
      state.cockpitSecondarySlide = (state.cockpitSecondarySlide + 1) % COCKPIT_SECONDARY_SLIDES.length;
      renderCockpit(state.lastSnapshot);
    }
  }
}

function syncCockpitCarouselTimer() {
  if (isCockpitLayout(state.layout)) {
    if (state.cockpitCarouselTimer === null) {
      state.cockpitCarouselTimer = window.setInterval(tickCockpitCarousels, 100);
    }
  } else if (state.cockpitCarouselTimer !== null) {
    window.clearInterval(state.cockpitCarouselTimer);
    state.cockpitCarouselTimer = null;
  }
}

for (const button of elements.layoutButtons) {
  button.addEventListener("click", () => {
    applyLayout(button.dataset.layoutOption);
    renderEffectiveSettings();
  });
}

elements.fullscreenButton?.addEventListener("click", () => {
  toggleFullscreen();
});

elements.cockpitFullscreenButton?.addEventListener("click", () => {
  toggleFullscreen();
});

elements.cockpitSettingsButton?.addEventListener("click", () => {
  openSettingsDialog();
});

elements.cockpitPauseButton?.addEventListener("click", () => {
  setPaused(!state.paused);
});

// Delegate gestures to the stable workspace: telemetry replaces the cards regularly.
function bindCockpitSwipes(workspace) {
  let gesture = null;
  let heldTouchIdentifier = null;
  const releaseTouch = () => {
    heldTouchIdentifier = null;
    cockpitTouchActive = false;
    if (cockpitResizePending) {
      cockpitResizePending = false;
      renderCockpit(state.lastSnapshot);
    }
  };
  const selector = "#cockpit-status-card, #cockpit-thermals-card, #cockpit-secondary-card";
  workspace.addEventListener("touchstart", (event) => {
    gesture = null;
    if (!cockpitIsMobile() || event.touches.length !== 1) return;
    const card = event.target.closest?.(selector);
    if (!card) return;
    const touch = event.touches[0];
    cockpitTouchActive = true;
    heldTouchIdentifier = touch.identifier;
    gesture = { id: card.id, identifier: touch.identifier, x: touch.clientX, y: touch.clientY };
  }, { passive: true });
  // Other fingers can land outside the workspace. Track the original contact globally
  // so their release order cannot strand the render hold or trigger a swipe.
  document.addEventListener("touchstart", (event) => {
    if (event.touches.length !== 1) gesture = null;
  }, { passive: true });
  document.addEventListener("touchmove", (event) => {
    if (event.touches.length !== 1) gesture = null;
  }, { passive: true });
  const trackedTouchRemains = (event) =>
    heldTouchIdentifier !== null && Array.from(event.touches).some((touch) => touch.identifier === heldTouchIdentifier);
  document.addEventListener("touchcancel", (event) => {
    gesture = null;
    if (heldTouchIdentifier !== null && !trackedTouchRemains(event)) releaseTouch();
  }, { passive: true });
  document.addEventListener("touchend", (event) => {
    if (heldTouchIdentifier === null || trackedTouchRemains(event)) return;
    const start = gesture;
    gesture = null;
    releaseTouch();
    if (!start || !cockpitIsMobile() || event.touches.length > 0) return;
    const touch = Array.from(event.changedTouches).find((item) => item.identifier === start.identifier);
    if (!touch) return;
    const dx = touch.clientX - start.x;
    const dy = touch.clientY - start.y;
    if (Math.abs(dx) < COCKPIT_SWIPE_MIN_PX || Math.abs(dx) <= Math.abs(dy) * COCKPIT_SWIPE_AXIS_RATIO) return;
    const nav = start.id === "cockpit-status-card" ? "alert" : start.id === "cockpit-thermals-card" ? "thermal" : "sec";
    const button = workspace.querySelector(`[data-cockpit-${nav}-nav="${dx < 0 ? 1 : -1}"]`);
    if (!button) return;
    event.preventDefault(); // Suppress the synthesized drill-down click after a swipe.
    button.click();
  }, { passive: false });
}
if (elements.cockpitWorkspace) bindCockpitSwipes(elements.cockpitWorkspace);

elements.cockpitWorkspace?.addEventListener("click", (event) => {
  const target = event.target instanceof Element ? event.target : null;
  if (!target) return;

  const colsBtn = target.closest("[data-cockpit-alert-cols]");
  if (colsBtn) {
    setAlertColumns(colsBtn.dataset.cockpitAlertCols);
    return;
  }
  const alertNav = target.closest("[data-cockpit-alert-nav]");
  if (alertNav) {
    const staleMsg =
      elements.stalenessBanner && !elements.stalenessBanner.hidden ? elements.stalenessBanner.textContent?.trim() : "";
    const alerts = deriveStatusAlerts(state.lastSnapshot, state.daemonSettings.thresholds, {
      thermalHistory: state.thermalHistory,
      staleMessage: staleMsg || undefined,
    });
    const pages = paginateStatusAlerts(alerts, effectiveAlertColumns(state.alertColumns, cockpitViewportWidth()), state.alertSpeed);
    if (pages.length > 0) {
      state.cockpitAlertPage = (state.cockpitAlertPage + Number(alertNav.dataset.cockpitAlertNav) + pages.length) % pages.length;
      state.cockpitAlertElapsedMs = 0;
      renderCockpit(state.lastSnapshot);
    }
    return;
  }
  const alertPause = target.closest("[data-cockpit-alert-pause]");
  if (alertPause) {
    state.cockpitAlertPaused = !state.cockpitAlertPaused;
    renderCockpit(state.lastSnapshot);
    return;
  }
  const alertPick = target.closest("[data-cockpit-alert-pick]");
  if (alertPick) {
    const effCols = effectiveAlertColumns(state.alertColumns, cockpitViewportWidth());
    state.cockpitAlertPage = Math.floor(Number(alertPick.dataset.cockpitAlertPick) / effCols);
    state.cockpitAlertElapsedMs = 0;
    renderCockpit(state.lastSnapshot);
    return;
  }
  const tNav = target.closest("[data-cockpit-thermal-nav]");
  if (tNav) {
    state.cockpitThermalSlide =
      (state.cockpitThermalSlide + Number(tNav.dataset.cockpitThermalNav) + COCKPIT_THERMAL_SLIDES.length) %
      COCKPIT_THERMAL_SLIDES.length;
    state.cockpitThermalElapsedMs = 0;
    renderCockpit(state.lastSnapshot);
    return;
  }
  const tPick = target.closest("[data-cockpit-thermal-pick]");
  if (tPick) {
    state.cockpitThermalSlide = Number(tPick.dataset.cockpitThermalPick) % COCKPIT_THERMAL_SLIDES.length;
    state.cockpitThermalElapsedMs = 0;
    renderCockpit(state.lastSnapshot);
    return;
  }
  const sNav = target.closest("[data-cockpit-sec-nav]");
  if (sNav) {
    state.cockpitSecondarySlide =
      (state.cockpitSecondarySlide + Number(sNav.dataset.cockpitSecNav) + COCKPIT_SECONDARY_SLIDES.length) %
      COCKPIT_SECONDARY_SLIDES.length;
    state.cockpitSecondaryElapsedMs = 0;
    renderCockpit(state.lastSnapshot);
    return;
  }
  const sPick = target.closest("[data-cockpit-sec-pick]");
  if (sPick) {
    state.cockpitSecondarySlide = Number(sPick.dataset.cockpitSecPick) % COCKPIT_SECONDARY_SLIDES.length;
    state.cockpitSecondaryElapsedMs = 0;
    renderCockpit(state.lastSnapshot);
    return;
  }
  const pSort = target.closest("[data-cockpit-proc-sort]");
  if (pSort) {
    state.cockpitProcSort = pSort.dataset.cockpitProcSort;
    renderCockpit(state.lastSnapshot);
    return;
  }
  const drill = target.closest("[data-cockpit-drill]");
  if (drill) {
    drillDownFromCockpit(drill.dataset.cockpitDrill);
  }
});

document.addEventListener("keydown", (event) => {
  if (event.metaKey || event.ctrlKey || event.altKey) return;
  const tag = event.target instanceof HTMLElement ? event.target.tagName : "";
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || event.target?.isContentEditable) return;
  if (elements.settingsDialog?.open || elements.confirmationDialog?.open || elements.settingsTokenDialog?.open || elements.processDetailDialog?.open) return;

  const key = event.key.toLowerCase();
  if (key === "c") {
    applyLayout(isCockpitLayout(state.layout) ? "standard" : state.lastCockpitLayout);
    renderEffectiveSettings();
  } else if (key === "f") {
    toggleFullscreen();
  } else if (isCockpitLayout(state.layout)) {
    if (key === "1") applyLayout("bento");
    else if (key === "2") applyLayout("mission");
    else if (key === "3") applyLayout("wallboard");
  }
});

window.addEventListener("resize", () => {
  state.historyChartInstance?.resize();
  redrawCharts();
  if (isCockpitLayout(state.layout)) {
    if (cockpitTouchActive) cockpitResizePending = true;
    else renderCockpit(state.lastSnapshot);
  }
});

// The update preference is local to this daemon. Never send it through the
// dashboard document, settings preview, import or export.
const releaseCheck = {
  group: document.querySelector("#updates-group"),
  manual: document.querySelector("#update-check"),
  daily: document.querySelector("#update-daily"),
  result: document.querySelector("#update-result"),
  message: document.querySelector("#update-message"),
  notice: document.querySelector("#release-notice"),
  link: document.querySelector("#update-release"),
  lastSuccess: "",
  busy: false,
};

function renderReleaseCheck(info) {
  const { group, daily, result, notice, link } = releaseCheck;
  setHidden(group, false);
  daily.setAttribute("aria-checked", String(info.daily));
  setText(daily, info.daily ? "Daily checks on" : "Daily checks off");
  const labels = {
    available: "Update available",
    current: "Up to date",
    ahead: "This build is newer than the latest release",
    unchecked: "No successful check yet",
    stale: "Previous result expired",
  };
  const last = info.lastSuccessMs ? " Last success " + new Date(info.lastSuccessMs).toLocaleString() + "." : "";
  releaseCheck.lastSuccess = last;
  const fresh = !info.failed && info.status !== "stale";
  const versions = "Installed " + info.installed + (fresh && info.latest ? ", latest " + info.latest : "") + ".";
  const label = info.failed ? "Last check failed" : labels[info.status];
  setText(result, [label + ".", versions, info.method, last].filter(Boolean).join(" "));
  const available = fresh && info.status === "available";
  setText(notice, available ? "TinyTop " + info.latest + " available · Settings → General → Daemon" : "");
  setHidden(notice, !available);
  const validVersion = fresh && /^\d+\.\d+\.\d+$/u.test(info.latest);
  setHidden(link, !validVersion);
  if (validVersion) link.href = "https://github.com/michelabboud/tinytop/releases/tag/v" + info.latest;
  else link.removeAttribute("href");
}

async function refreshReleaseCheck(action = "read") {
  const ui = releaseCheck;
  if (IS_EMBED_VIEW || !ui.group || ui.busy) return;
  ui.busy = true;
  ui.manual.disabled = ui.daily.disabled = true;
  const read = action === "read";
  const manual = action === "manual";
  if (!read) setText(ui.message, manual ? "Checking GitHub…" : "Saving preference…");
  try {
    const url = apiPath(manual ? "/api/updates/check" : "/api/updates");
    const response = read ? await fetch(url, { cache: "no-store" })
      : await settingsFetch(url, manual ? { method: "POST", cache: "no-store" } : {
        method: "PUT", cache: "no-store", headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ daily: ui.daily.getAttribute("aria-checked") !== "true" }),
      });
    const info = await response.json();
    if (!response.ok) throw new Error(info.error || "Update checks unavailable.");
    renderReleaseCheck(info);
    setText(ui.message, "");
  } catch (error) {
    if (!read || !ui.group.hidden) setText(ui.message, error instanceof Error ? error.message : "Update checks unavailable.");
    if (read || manual) {
      setHidden(ui.notice, true);
      setHidden(ui.link, true);
      setText(ui.result, "Current release status unavailable." + ui.lastSuccess);
    }
  } finally {
    ui.busy = false;
    ui.manual.disabled = ui.daily.disabled = false;
  }
}

releaseCheck.manual?.addEventListener("click", () => refreshReleaseCheck("manual"));
releaseCheck.daily?.addEventListener("click", () => refreshReleaseCheck("daily"));

async function startDashboard() {
  const settings = await fetchSettings();
  applyInitialBrowserSettings(settings);
  await fetchVersion();
  await fetchHistory();
  await fetchHistoryCoverage();
  await fetchSnapshot();
  state.timer = window.setInterval(fetchSnapshot, state.pollMs);
  if (!IS_EMBED_VIEW) {
    void refreshReleaseCheck();
    // Only read the daemon cache. The browser never asks GitHub directly.
    const releaseCacheRefreshMs = 15 * 60 * 1000;
    window.setInterval(() => refreshReleaseCheck(), releaseCacheRefreshMs);
  }
}

startDashboard();
