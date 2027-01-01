const MIN_FREE_BYTES = 256 * 1024 * 1024;
const MAX_HISTORY_PAGE_SIZE = 10_000;
const DAY_MS = 86_400_000;
const LONG_HISTORY_WINDOW_KEYS = new Set(["6h", "24h", "7d", "30d", "90d", "1y", "all"]);
const FALLBACK_WINDOW_KEYS = ["all", "1y", "90d", "30d", "7d", "24h", "6h", "1h", "15m", "live"];
const TIER_ORDER = new Map([
  ["l1", 1],
  ["l2", 2],
  ["l3", 3],
  ["l4", 4],
]);
const OPTIONAL_WOULD_DELETE_FIELDS = new Set([
  "gpuSampleRows",
  "sensorSampleRows",
  "processSampleRows",
  "fsVolumeSampleRows",
  "fsMountEventRows",
  "ioSampleRows",
  "netSampleRows",
]);
const WOULD_DELETE_FIELDS = [
  "l1Rows",
  "l2Buckets",
  "l3Buckets",
  "l4Buckets",
  "processFastRows",
  "processSampleRows",
  "fsVolumeSampleRows",
  "fsMountEventRows",
  "gpuSampleRows",
  "sensorSampleRows",
  "ioSampleRows",
  "netSampleRows",
];

function formatCoverageBytes(bytes) {
  const numeric = Number(bytes);
  if (!Number.isFinite(numeric) || numeric <= 0) return "0 B";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let value = numeric;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value >= 10 || unit === 0 ? 0 : 1)} ${units[unit]}`;
}

export function shouldFetchCoverage(
  { lastFetchedAtMs, nowMs, inFlight, force },
  minIntervalMs = 15_000,
) {
  if (inFlight) return false;
  if (force) return true;
  return Number(nowMs) - Number(lastFetchedAtMs) >= minIntervalMs;
}

export function describeDiskCoverage(disk) {
  const minimum = formatCoverageBytes(disk?.minFreeBytes);
  if (disk?.freeBytes == null) {
    return `History disk check: not measured yet; minimum ${minimum}.`;
  }
  if (disk?.pressure) {
    return `Disk pressure: ${formatCoverageBytes(disk.freeBytes)} free is below ${minimum}. Shrink history or free disk before extending retention.`;
  }
  return `History disk check: ${formatCoverageBytes(disk.freeBytes)} free; minimum ${minimum}.`;
}

export const HISTORY_WINDOWS = Object.freeze({
  live: { label: "Live", durationMs: 5 * 60 * 1000, pageSize: 240, source: "raw" },
  "15m": { label: "15m", durationMs: 15 * 60 * 1000, pageSize: 900, source: "raw" },
  "1h": { label: "1h", durationMs: 60 * 60 * 1000, pageSize: 2_400, source: "raw" },
  "6h": { label: "6h", durationMs: 6 * 60 * 60 * 1000, pageSize: MAX_HISTORY_PAGE_SIZE, source: "auto" },
  "24h": { label: "24h", durationMs: 24 * 60 * 60 * 1000, pageSize: MAX_HISTORY_PAGE_SIZE, source: "auto" },
  "7d": { label: "7d", durationMs: 7 * DAY_MS, pageSize: MAX_HISTORY_PAGE_SIZE, source: "auto" },
  "30d": { label: "30d", durationMs: 30 * DAY_MS, pageSize: MAX_HISTORY_PAGE_SIZE, source: "auto" },
  "90d": { label: "90d", durationMs: 90 * DAY_MS, pageSize: MAX_HISTORY_PAGE_SIZE, source: "auto" },
  "1y": { label: "1y", durationMs: 365 * DAY_MS, pageSize: MAX_HISTORY_PAGE_SIZE, source: "auto" },
  all: { label: "All", durationMs: null, pageSize: MAX_HISTORY_PAGE_SIZE, source: "auto" },
});

export function normalizeHistorySamples(samples, source) {
  const byTimestamp = new Map();
  if (!Array.isArray(samples)) return [];

  for (const sample of samples) {
    if (!sample?.snapshot) continue;
    const snapshotTimestamp = Date.parse(sample.snapshot.timestamp);
    const capturedAt = Number.isFinite(Number(sample.capturedAtMs))
      ? Number(sample.capturedAtMs)
      : Number.isFinite(snapshotTimestamp)
        ? snapshotTimestamp
        : Date.now();
    byTimestamp.set(capturedAt, {
      capturedAt,
      snapshot: sample.snapshot,
      ...(sample.processCpuUnreliable === true ? { processCpuUnreliable: true } : {}),
      source: typeof sample.source === "string" ? sample.source : source,
    });
  }

  return Array.from(byTimestamp.values()).sort((left, right) => left.capturedAt - right.capturedAt);
}

export function formatPressureValue(value) {
  return Number.isFinite(value) ? value.toFixed(2) : "—";
}

export function pressureMaximum(values) {
  const finiteValues = values.filter((value) => Number.isFinite(value));
  return finiteValues.length > 0 ? Math.max(...finiteValues) : null;
}

export function formatCount(value) {
  return Number.isFinite(value) ? String(value) : "—";
}

export function formatGpuPercent(value) {
  return Number.isFinite(value) ? `${value.toFixed(1)}%` : "—";
}

export function formatGpuMemory(usedBytes, totalBytes) {
  if (!Number.isFinite(usedBytes)) return "—";
  if (!Number.isFinite(totalBytes)) return formatCoverageBytes(usedBytes);
  return `${formatCoverageBytes(usedBytes)} / ${formatCoverageBytes(totalBytes)}`;
}

export function formatGpuTemperature(value) {
  return Number.isFinite(value) ? `${Math.round(value)} °C` : "";
}

export function formatSensorValue(value) {
  return Number.isFinite(value) ? `${value.toFixed(1)} °C` : "—";
}

export function formatSensorThreshold(max, crit) {
  const thresholds = [];
  if (Number.isFinite(max)) thresholds.push(`max ${Math.round(max)} °C`);
  if (Number.isFinite(crit)) thresholds.push(`crit ${Math.round(crit)} °C`);
  return thresholds.join(" · ");
}

function usableSensorThreshold(value) {
  return Number.isFinite(value) && value > 0 && value <= 200;
}

export const THERMAL_TOP_CARD_LIMIT = 12;

export const THERMAL_TIER_THRESHOLDS = Object.freeze({
  warm: 50,
  hot: 70,
  critical: 85,
  fallbackCeiling: 100,
});

export const THERMAL_BAR_FLOOR_C = 20;
export const THERMAL_BAR_HEADROOM_C = 10;
export const THERMAL_WARM_MARGIN_C = 10;

export const THERMAL_SUBSYSTEM_LIMITS = Object.freeze({
  "CPU / PMU": Object.freeze({ warn: 85, crit: 95 }),
  GPU: Object.freeze({ warn: 80, crit: 88 }),
  "SoC / Die": Object.freeze({ warn: 90, crit: 100 }),
  Drives: Object.freeze({ warn: 70, crit: 80 }),
  "Storage / NAND": Object.freeze({ warn: 70, crit: 80 }),
  Battery: Object.freeze({ warn: 45, crit: 55 }),
  "Power / VRM": Object.freeze({ warn: 90, crit: 110 }),
  "System / Board": Object.freeze({ warn: 60, crit: 75 }),
  default: Object.freeze({ warn: 80, crit: 95 }),
});

const GENERIC_THERMAL_CHIPS = new Set(["macos", "apple", "windows", "sysinfo", "unknown", ""]);

export function sensorBarPercent(value, max, crit) {
  const ceiling = usableSensorThreshold(crit) ? crit : usableSensorThreshold(max) ? max : null;
  if (ceiling === null || !Number.isFinite(value)) return null;
  return Math.min(100, Math.max(0, (value / ceiling) * 100));
}

export function sensorCardBarPercent(value, max, crit) {
  const explicit = sensorBarPercent(value, max, crit);
  if (explicit !== null) return explicit;
  if (!Number.isFinite(value)) return null;
  return Math.min(100, Math.max(0, (value / THERMAL_TIER_THRESHOLDS.fallbackCeiling) * 100));
}

export function sensorSeverity(value, max, crit) {
  if (usableSensorThreshold(crit) && Number.isFinite(value) && value >= crit) return "critical";
  if (usableSensorThreshold(max) && Number.isFinite(value) && value >= max) return "warn";
  return "normal";
}

export function sensorThermalTier(value, max, crit) {
  if (!Number.isFinite(value)) return "unknown";
  if (usableSensorThreshold(crit) && value >= crit) return "critical";
  if (usableSensorThreshold(max) && value >= max) return "hot";
  if (value >= THERMAL_TIER_THRESHOLDS.critical) return "critical";
  if (value >= THERMAL_TIER_THRESHOLDS.hot) return "hot";
  if (value >= THERMAL_TIER_THRESHOLDS.warm) return "warm";
  return "cool";
}

export function sensorThermalTierLabel(tier) {
  switch (tier) {
    case "critical":
      return "CRIT";
    case "hot":
      return "HOT";
    case "warm":
      return "WARM";
    case "cool":
      return "COOL";
    default:
      return "—";
  }
}

export function isTemperatureSensor(sensor) {
  return sensor?.kind === "temp" || sensor?.kind === "temperature";
}

function driveKey(sensor) {
  return /^drive-(?:nvme|sata)-.+-temp[0-9]+$/u.test(sensor?.stableId)
    ? sensor.stableId.replace(/-temp[0-9]+$/u, "")
    : null;
}

// The daemon expires this envelope when the next slow sample is due. Keep
// the original capture time so a dashboard poll never creates a new reading.
export function displaySensors(snapshot) {
  const sensors = Array.isArray(snapshot?.sensors) ? snapshot.sensors : [];
  const sample = snapshot?.driveSample;
  if (!Number.isFinite(sample?.capturedAtMs) || !Array.isArray(sample.sensors)) return sensors;
  const drives = sample.sensors.filter((sensor) => isTemperatureSensor(sensor) && driveKey(sensor));
  const ids = new Set(drives.map((sensor) => sensor.stableId));
  return [
    ...sensors.filter((sensor) => !ids.has(sensor?.stableId)),
    ...drives.map((sensor) => ({ ...sensor, capturedAtMs: sample.capturedAtMs })),
  ];
}

const PWM_FULL_SCALE = 255;

export function formatFanValue(sensor) {
  if (!Number.isFinite(sensor?.value) || sensor.value < 0) return null;
  if (sensor.kind === "fan") return `${sensor.value} RPM`;
  if (sensor.kind === "pwm" && sensor.value <= PWM_FULL_SCALE) {
    return `${Math.round(sensor.value * 100 / PWM_FULL_SCALE)}%`;
  }
  return null;
}

export function sensorIdentityKey(sensor) {
  if (typeof sensor?.stableId === "string" && sensor.stableId.length > 0) return sensor.stableId;
  const chip = typeof sensor?.chip === "string" && sensor.chip.length > 0 ? sensor.chip : "unknown";
  const label = typeof sensor?.label === "string" ? sensor.label : "";
  return `${chip}::${label}`;
}

export function classifySensorSubsystem(sensor) {
  const chip = typeof sensor?.chip === "string" ? sensor.chip.trim() : "";
  const chipLower = chip.toLowerCase();
  if (driveKey(sensor)) return "Drives";
  if (chip.length > 0 && !GENERIC_THERMAL_CHIPS.has(chipLower)) {
    return chip;
  }
  const label = String(sensor?.label ?? "");
  if (/\bgpu\b|agx|radeon|amdgpu|nvidia|gfx/i.test(label)) return "GPU";
  if (/\bcpu\b|\bcore\b|package|tdie|tctl|tccd|p-?core|e-?core|peci|efficiency|performance/i.test(label)) {
    return "CPU / PMU";
  }
  if (/\bsoc\b|\bmtr\b|\bane\b|\bisp\b|disp|tdev|pmgr|\bdie\b/i.test(label)) return "SoC / Die";
  if (/\bnand\b|\bnvme\b|\bssd\b|\bdisk\b|\bdrive\b|composite/i.test(label)) return "Storage / NAND";
  if (/\bbatt|charger|gas gauge/i.test(label)) return "Battery";
  if (/\bpower\b|\bvrm\b|\bpsu\b|\bpmu\b/i.test(label)) return "Power / VRM";
  return "System / Board";
}

export function sensorEffectiveLimits(sensor) {
  const hasMax = usableSensorThreshold(sensor?.max);
  const hasCrit = usableSensorThreshold(sensor?.crit);
  if (hasMax || hasCrit) {
    const crit = hasCrit ? sensor.crit : sensor.max + THERMAL_WARM_MARGIN_C;
    const warn = hasMax ? Math.min(sensor.max, crit) : Math.max(THERMAL_BAR_FLOOR_C, crit - THERMAL_WARM_MARGIN_C);
    return { warn, crit, source: "hardware" };
  }
  const subsystem = classifySensorSubsystem(sensor);
  const limits = THERMAL_SUBSYSTEM_LIMITS[subsystem] ?? THERMAL_SUBSYSTEM_LIMITS.default;
  return { warn: limits.warn, crit: limits.crit, source: "subsystem" };
}

export function sensorHeadroomC(sensor) {
  if (!Number.isFinite(sensor?.value)) return Number.POSITIVE_INFINITY;
  const { crit } = sensorEffectiveLimits(sensor);
  return crit - sensor.value;
}

export function sensorHeadroomTier(sensor) {
  const value = sensor?.value;
  if (!Number.isFinite(value)) return "unknown";
  const { warn, crit } = sensorEffectiveLimits(sensor);
  if (value >= crit) return "critical";
  if (value >= warn) return "hot";
  if (value >= warn - THERMAL_WARM_MARGIN_C) return "warm";
  return "cool";
}

export function sensorScalePercent(value, sensor) {
  if (!Number.isFinite(value)) return null;
  const { crit } = sensorEffectiveLimits(sensor);
  const lo = THERMAL_BAR_FLOOR_C;
  const hi = Math.max(lo + 10, crit + THERMAL_BAR_HEADROOM_C);
  return Math.min(100, Math.max(0, ((value - lo) / (hi - lo)) * 100));
}

export function sensorRatePerMin(samples) {
  if (!Array.isArray(samples) || samples.length < 2) return null;
  const newest = samples[samples.length - 1];
  if (!Number.isFinite(newest?.value) || !Number.isFinite(newest?.atMs)) return null;
  const targetAtMs = newest.atMs - 30_000;
  let baseline = samples[0];
  for (let i = samples.length - 2; i >= 0; i -= 1) {
    baseline = samples[i];
    if (samples[i].atMs <= targetAtMs) break;
  }
  if (!Number.isFinite(baseline?.value) || !Number.isFinite(baseline?.atMs)) return null;
  const elapsedMs = newest.atMs - baseline.atMs;
  if (elapsedMs < 3_000) return null;
  return ((newest.value - baseline.value) / elapsedMs) * 60_000;
}

export function isCoreLikeSensor(sensor) {
  const label = String(sensor?.label ?? "");
  return /(?:pmu\s*tdie|core\s*\d+|tccd\d+|p-?core|e-?core|cpu\s*\d+)/i.test(label);
}

export function shortCoreLabel(label, index) {
  const text = String(label ?? "").trim();
  const coreMatch = /(?:core|tdie|tccd|cpu)\s*#?(\d+)/i.exec(text);
  if (coreMatch) return `C${coreMatch[1]}`;
  if (text.length > 0 && text.length <= 6) return text;
  return `C${index}`;
}

export function sortSensorsByTemperature(sensors) {
  if (!Array.isArray(sensors) || sensors.length === 0) return [];
  return sensors.filter(isTemperatureSensor).sort((a, b) => {
    const aFinite = Number.isFinite(a?.value);
    const bFinite = Number.isFinite(b?.value);
    if (aFinite !== bFinite) return aFinite ? -1 : 1;
    if (aFinite && bFinite && b.value !== a.value) return b.value - a.value;
    const labelDiff = String(a?.label ?? "").localeCompare(String(b?.label ?? ""));
    if (labelDiff !== 0) return labelDiff;
    return String(a?.chip ?? "").localeCompare(String(b?.chip ?? ""));
  });
}

export function sortSensorsForView(sensors, sortMode = "headroom") {
  if (sortMode === "temp") return sortSensorsByTemperature(sensors);
  if (!Array.isArray(sensors) || sensors.length === 0) return [];
  return sensors.filter(isTemperatureSensor).sort((a, b) => {
    const aRoom = sensorHeadroomC(a);
    const bRoom = sensorHeadroomC(b);
    if (aRoom !== bRoom) return aRoom - bRoom;
    const aVal = Number.isFinite(a?.value) ? a.value : -Infinity;
    const bVal = Number.isFinite(b?.value) ? b.value : -Infinity;
    if (bVal !== aVal) return bVal - aVal;
    const labelDiff = String(a?.label ?? "").localeCompare(String(b?.label ?? ""));
    if (labelDiff !== 0) return labelDiff;
    return String(a?.chip ?? "").localeCompare(String(b?.chip ?? ""));
  });
}

export function summarizeSensors(sensors) {
  const list = Array.isArray(sensors) ? sensors.filter(isTemperatureSensor) : [];
  if (list.length === 0) {
    return { count: 0, peak: null, leastHeadroom: null, average: null, hotCount: 0, criticalCount: 0 };
  }
  const byTemp = sortSensorsByTemperature(list);
  const byHeadroom = sortSensorsForView(list, "headroom");
  let sum = 0;
  let finiteCount = 0;
  let hotCount = 0;
  let criticalCount = 0;
  for (const sensor of byTemp) {
    const tier = sensorHeadroomTier(sensor);
    if (tier === "critical") criticalCount += 1;
    else if (tier === "hot") hotCount += 1;
    if (Number.isFinite(sensor?.value)) {
      sum += sensor.value;
      finiteCount += 1;
    }
  }
  const hottest = byTemp[0];
  const peak =
    hottest && Number.isFinite(hottest.value)
      ? {
          label: String(hottest.label ?? "Sensor"),
          chip: String(hottest.chip ?? ""),
          value: hottest.value,
          tier: sensorHeadroomTier(hottest),
        }
      : null;
  const tightest = byHeadroom[0];
  const leastHeadroom =
    tightest && Number.isFinite(tightest.value)
      ? (() => {
          const limits = sensorEffectiveLimits(tightest);
          return {
            label: String(tightest.label ?? "Sensor"),
            chip: String(tightest.chip ?? ""),
            value: tightest.value,
            headroomC: limits.crit - tightest.value,
            warn: limits.warn,
            crit: limits.crit,
            tier: sensorHeadroomTier(tightest),
          };
        })()
      : null;
  return {
    count: list.length,
    peak,
    leastHeadroom,
    average: finiteCount > 0 ? sum / finiteCount : null,
    hotCount,
    criticalCount,
  };
}

export function groupSensorsForDisplay(sensors) {
  const sorted = sortSensorsForView(sensors, "headroom");
  if (sorted.length === 0) return [];
  const buckets = new Map();
  for (const sensor of sorted) {
    const name = classifySensorSubsystem(sensor);
    if (!buckets.has(name)) buckets.set(name, []);
    buckets.get(name).push(sensor);
  }
  return Array.from(buckets, ([name, readings]) => {
    const summary = summarizeSensors(readings);
    const coreCount = readings.filter(isCoreLikeSensor).length;
    return {
      key: name.toLowerCase().replace(/[^a-z0-9]+/gu, "-").replace(/^-|-$/gu, "") || "other",
      name,
      readings,
      count: readings.length,
      peak: summary.peak,
      leastHeadroom: summary.leastHeadroom,
      average: summary.average,
      tier: summary.leastHeadroom?.tier ?? summary.peak?.tier ?? "unknown",
      useCoreStrip: readings.length >= 4 && coreCount >= Math.ceil(readings.length * 0.6),
    };
  }).sort((a, b) => {
    const aRoom = a.leastHeadroom?.headroomC ?? Number.POSITIVE_INFINITY;
    const bRoom = b.leastHeadroom?.headroomC ?? Number.POSITIVE_INFINITY;
    if (aRoom !== bRoom) return aRoom - bRoom;
    const aPeak = Number.isFinite(a.peak?.value) ? a.peak.value : -Infinity;
    const bPeak = Number.isFinite(b.peak?.value) ? b.peak.value : -Infinity;
    if (bPeak !== aPeak) return bPeak - aPeak;
    return a.name.localeCompare(b.name);
  });
}

export function groupSensorsByChip(sensors) {
  if (!Array.isArray(sensors) || sensors.length === 0) return [];
  const groups = new Map();
  for (const sensor of sensors) {
    if (!isTemperatureSensor(sensor)) continue;
    const chip = typeof sensor?.chip === "string" && sensor.chip.length > 0 ? sensor.chip : "unknown";
    if (!groups.has(chip)) groups.set(chip, []);
    groups.get(chip).push(sensor);
  }
  return Array.from(groups, ([chip, readings]) => ({ chip, readings }));
}

export function describeGpuAdapter(adapter) {
  const name = typeof adapter?.name === "string" && adapter.name.length > 0 ? adapter.name : adapter?.id;
  return {
    name,
    meta: `${adapter?.vendor} · ${adapter?.driver}`,
    busy: formatGpuPercent(adapter?.busyPercent),
    memory: formatGpuMemory(adapter?.memoryUsedBytes, adapter?.memoryTotalBytes),
    temperature: formatGpuTemperature(adapter?.temperatureC),
  };
}

export function gpuColumnVisible(processes) {
  return Array.isArray(processes) && processes.some((process) => Number.isFinite(process?.gpuPercent));
}

export function gpuPercentSortValue(process) {
  return Number.isFinite(process?.gpuPercent) ? process.gpuPercent : -1;
}

/**
 * The two process lists of one sample.
 *
 * Since schema v6 (ADR 0036) a sample is a union: the top N by CPU followed by
 * the memory-only members of the top N by memory, where memory is resident
 * memory plus swap. Each row says which list it is in through two optional
 * zero-based ranks, `cpuRank` and `memoryRank`. The dashboard never shows the
 * union; it shows one list, and these are the only rules that pick it.
 */
export const PROCESS_VIEWS = Object.freeze(["cpu", "memory"]);
export const DEFAULT_PROCESS_VIEW = "cpu";

// The sort a view starts in. "rank" is the shown list's own order; in the CPU
// list that order is CPU descending, which is the sort the table always had.
const NATURAL_PROCESS_SORT = Object.freeze({
  cpu: Object.freeze({ key: "cpu", direction: "desc" }),
  memory: Object.freeze({ key: "rank", direction: "desc" }),
});

export const PROCESS_VIEW_DESCRIPTIONS = Object.freeze({
  cpu: "Top local processes by CPU usage.",
  memory: "Top local processes by memory: RSS plus swap, so a swapped-out process still ranks.",
});

export const NO_MEMORY_LIST_NOTICE =
  "This capture has no by-memory list: it was recorded without memory ranks or per-process swap, so its processes are shown by CPU.";

function processRank(process, key) {
  const rank = process?.[key];
  return Number.isInteger(rank) && rank >= 0 ? rank : null;
}

function rankedBy(rows, key) {
  return rows
    .map((process, index) => ({ process, index, rank: processRank(process, key) }))
    .filter((entry) => entry.rank !== null)
    .sort((left, right) => left.rank - right.rank || left.index - right.index)
    .map((entry) => entry.process);
}

/**
 * Splits one sample's rows into the CPU list and the memory list.
 *
 * - A row is in a list only when it carries that list's rank. A row with
 *   neither rank beside ranked rows (a mixed capture, ADR 0037) is in neither.
 * - When NO row carries any rank the rows came from a producer that knows one
 *   list only, the top N by CPU in CPU order (the legacy Bun collector): they
 *   are the CPU list as received.
 * - `memory` is `null`, not empty, when the sample has rows and none of them
 *   has a `memoryRank`: a pre-v6 writer recorded it and there is no by-memory
 *   list to show. An empty sample has two empty lists and nothing to explain.
 */
export function processListsFrom(processes) {
  const rows = Array.isArray(processes) ? processes.filter((process) => process && typeof process === "object") : [];
  if (rows.length === 0) return { cpu: [], memory: [] };
  const anyCpuRank = rows.some((process) => processRank(process, "cpuRank") !== null);
  const anyMemoryRank = rows.some((process) => processRank(process, "memoryRank") !== null);
  if (!anyCpuRank && !anyMemoryRank) return { cpu: rows, memory: null };
  return {
    cpu: rankedBy(rows, "cpuRank"),
    memory: anyMemoryRank ? rankedBy(rows, "memoryRank") : null,
  };
}

/**
 * The list the table shows for a requested view. A request for the memory
 * list of a sample that has none is answered with the CPU list and
 * `memoryAvailable: false`, so the caller can say so instead of showing an
 * empty table. The stored preference is not changed by this.
 */
export function processViewFor(processes, requestedView) {
  const lists = processListsFrom(processes);
  const memoryAvailable = lists.memory !== null;
  const view = requestedView === "memory" && memoryAvailable ? "memory" : "cpu";
  return {
    view,
    rows: view === "memory" ? lists.memory : lists.cpu,
    memoryAvailable,
    notice: !memoryAvailable && requestedView === "memory" ? NO_MEMORY_LIST_NOTICE : null,
  };
}

// Rank means RSS + swap only on a real memory list. Respect an explicit
// column choice and leave the saved preference intact across captures.
export function displayedProcessSort(view, sort, hasGpu) {
  if ((view === "cpu" && sort.key === "rank") || (!hasGpu && sort.key === "gpu")) {
    return naturalProcessSort(view);
  }
  return sort;
}

export function naturalProcessSort(view) {
  return { ...(NATURAL_PROCESS_SORT[view] ?? NATURAL_PROCESS_SORT[DEFAULT_PROCESS_VIEW]) };
}

// Unknown swap sorts below a real zero, the way an unknown GPU share does.
export function swapBytesSortValue(process) {
  return Number.isFinite(process?.swapBytes) && process.swapBytes >= 0 ? process.swapBytes : -1;
}

/**
 * Orders the SHOWN list by a column. "rank" (and anything unknown) keeps the
 * list's own order. Ties keep the list's order too, in both directions.
 */
export function sortProcessRows(rows, sort) {
  const list = Array.isArray(rows) ? [...rows] : [];
  const valueOf = {
    pid: (process) => process.pid,
    cpu: (process) => process.cpuPercent,
    memory: (process) => process.memoryPercent,
    rss: (process) => process.rssBytes,
    swap: swapBytesSortValue,
    gpu: gpuPercentSortValue,
  }[sort?.key];
  if (!valueOf) return list;
  const direction = sort?.direction === "asc" ? 1 : -1;
  return list.sort((left, right) => (Number(valueOf(left)) - Number(valueOf(right))) * direction);
}

// Absent swap is unknown and reads as a dash; a present 0 is a measured zero.
export function formatSwapBytes(value) {
  return Number.isFinite(value) && value >= 0 ? formatCoverageBytes(value) : "—";
}

// Counts the shown list, never the union the sample carries.
export function processCounterText(visibleCount, listCount) {
  return `${visibleCount} / ${listCount} rows`;
}

export function processGroupKey(command) {
  const raw = typeof command === "string" ? command.trim() : "";
  if (raw.length === 0) return "(unknown)";
  const windowsExeMatch = /^"?([A-Za-z]:\\[^"]*?\.exe)\b/iu.exec(raw);
  const firstToken = windowsExeMatch ? windowsExeMatch[1] : (raw.split(/\s+/u)[0] ?? "");
  if (firstToken.startsWith("[") && firstToken.endsWith("]")) {
    const inner = firstToken.slice(1, -1);
    const slash = inner.indexOf("/");
    return slash > 0 ? `[${inner.slice(0, slash)}]` : firstToken;
  }
  const stripped = firstToken.startsWith("-") && firstToken.length > 1 ? firstToken.slice(1) : firstToken;
  const parts = stripped.split(/[\\/]/u).filter((part) => part.length > 0);
  return parts.length > 0 ? parts.at(-1) : "(unknown)";
}

export function groupProcessesByApp(rows, sort = { key: "cpu", direction: "desc" }) {
  const list = Array.isArray(rows) ? rows.filter((process) => process && typeof process === "object") : [];
  if (list.length === 0) return [];

  const byKey = new Map();
  for (const process of list) {
    const key = processGroupKey(process.command);
    let group = byKey.get(key);
    if (!group) {
      group = {
        key,
        count: 0,
        cpuPercent: 0,
        memoryPercent: 0,
        rssBytes: 0,
        swapBytes: null,
        gpuPercent: null,
        footprintBytes: 0,
        processes: [],
      };
      byKey.set(key, group);
    }
    group.count += 1;
    group.cpuPercent += Number.isFinite(Number(process.cpuPercent)) ? Number(process.cpuPercent) : 0;
    group.memoryPercent += Number.isFinite(Number(process.memoryPercent)) ? Number(process.memoryPercent) : 0;
    group.rssBytes += Number.isFinite(Number(process.rssBytes)) ? Number(process.rssBytes) : 0;
    if (Number.isFinite(process.swapBytes) && process.swapBytes >= 0) {
      group.swapBytes = (group.swapBytes ?? 0) + process.swapBytes;
    }
    if (Number.isFinite(process.gpuPercent)) {
      group.gpuPercent = (group.gpuPercent ?? 0) + process.gpuPercent;
    }
    group.footprintBytes = group.rssBytes + (group.swapBytes ?? 0);
    group.processes.push(process);
  }

  const groups = Array.from(byKey.values());
  const valueOf = {
    rank: (group) => group.footprintBytes,
    pid: (group) => group.count,
    cpu: (group) => group.cpuPercent,
    memory: (group) => group.memoryPercent,
    rss: (group) => group.rssBytes,
    swap: (group) => (group.swapBytes === null ? -1 : group.swapBytes),
    gpu: (group) => (group.gpuPercent === null ? -1 : group.gpuPercent),
  }[sort?.key ?? "cpu"] ?? ((group) => group.cpuPercent);
  const direction = sort?.direction === "asc" ? 1 : -1;

  return groups.sort(
    (left, right) =>
      (Number(valueOf(left)) - Number(valueOf(right))) * direction || left.key.localeCompare(right.key),
  );
}

function finiteTimestamp(value) {
  const timestamp = Number(value);
  return Number.isFinite(timestamp) && timestamp > 0 ? timestamp : null;
}

function retainedOldestMs(coverage) {
  const timestamps = [];
  if (Array.isArray(coverage?.tiers)) {
    for (const tier of coverage.tiers) {
      if (tier?.enabled === false || Number(tier?.bucketCount ?? 0) <= 0) continue;
      const oldestMs = finiteTimestamp(tier?.oldestMs);
      if (oldestMs !== null) timestamps.push(oldestMs);
    }
  }

  const queryable = coverage?.archive?.queryable;
  if (queryable?.enabled !== false && Number(queryable?.bucketCount ?? 0) > 0) {
    const oldestMs = finiteTimestamp(queryable?.oldestMs);
    if (oldestMs !== null) timestamps.push(oldestMs);
  }

  const legacyOldestMs = finiteTimestamp(coverage?.oldestCapturedAtMs);
  if (legacyOldestMs !== null) timestamps.push(legacyOldestMs);
  return timestamps.length > 0 ? Math.min(...timestamps) : null;
}

export function historyWindowFor(key, coverage) {
  const windowKey = Object.hasOwn(HISTORY_WINDOWS, key) ? key : "live";
  const config = { ...HISTORY_WINDOWS[windowKey], disabled: false, reason: "" };

  if (coverage?.unavailable === true && LONG_HISTORY_WINDOW_KEYS.has(windowKey)) {
    return { ...config, disabled: true, reason: "runtime" };
  }

  if (windowKey === "all") {
    const sinceMs = retainedOldestMs(coverage);
    if (sinceMs !== null) return { ...config, sinceMs };

    const hasCoverageDetail = Array.isArray(coverage?.tiers) || coverage?.archive != null;
    return hasCoverageDetail
      ? { ...config, disabled: true, reason: "retentionLadder tiers/archive have no retained data" }
      : config;
  }

  if (windowKey === "live") return config;

  if (config.source === "raw" || !Array.isArray(coverage?.tiers)) return config;
  if (coverage?.archive?.queryable?.enabled === true) return config;

  const durationMs = Number(config.durationMs);
  const holdsStart = (tier) => {
    const keepDays = Number(tier?.keepDays);
    return Number.isFinite(keepDays) && (keepDays === 0 || keepDays * DAY_MS >= durationMs);
  };
  if (coverage.tiers.some((tier) => tier?.enabled === true && holdsStart(tier))) return config;

  const byCoarsest = (left, right) => (TIER_ORDER.get(right?.tier) ?? 0) - (TIER_ORDER.get(left?.tier) ?? 0);
  const disabledTier = coverage.tiers
    .filter((tier) => tier?.enabled === false && holdsStart(tier))
    .sort(byCoarsest)[0];
  if (disabledTier) {
    return { ...config, disabled: true, reason: `retentionLadder.${disabledTier.tier}.enabled` };
  }

  const coarsestEnabled = coverage.tiers.filter((tier) => tier?.enabled === true).sort(byCoarsest)[0];
  if (coarsestEnabled) {
    return { ...config, disabled: true, reason: `retentionLadder.${coarsestEnabled.tier}.keepDays` };
  }

  const coarsestPresent = coverage.tiers.filter((tier) => TIER_ORDER.has(tier?.tier)).sort(byCoarsest)[0];
  if (coarsestPresent) {
    return { ...config, disabled: true, reason: `retentionLadder.${coarsestPresent.tier}.enabled` };
  }
  return { ...config, disabled: true, reason: "retentionLadder tiers" };
}

export function fallbackWindowKey(key, coverage) {
  const windowKey = Object.hasOwn(HISTORY_WINDOWS, key) ? key : "live";
  if (!historyWindowFor(windowKey, coverage).disabled) return windowKey;

  const start = FALLBACK_WINDOW_KEYS.indexOf(windowKey);
  for (const candidate of FALLBACK_WINDOW_KEYS.slice(start + 1)) {
    if (candidate === "live" || !historyWindowFor(candidate, coverage).disabled) return candidate;
  }
  return "live";
}

export function ladderCapabilityFrom(settingsOrNull) {
  return Boolean(
    settingsOrNull &&
      typeof settingsOrNull === "object" &&
      Object.hasOwn(settingsOrNull, "retentionLadder"),
  );
}

export function otelCapabilityFrom(settingsOrNull) {
  return Boolean(
    settingsOrNull &&
      typeof settingsOrNull === "object" &&
      settingsOrNull.otel &&
      typeof settingsOrNull.otel === "object" &&
      !Array.isArray(settingsOrNull.otel),
  );
}

export function thermalCapabilityFrom(settingsOrNull) {
  return Boolean(
    settingsOrNull &&
      typeof settingsOrNull === "object" &&
      settingsOrNull.thermal &&
      typeof settingsOrNull.thermal === "object" &&
      !Array.isArray(settingsOrNull.thermal),
  );
}

export function alertsCapabilityFrom(settingsOrNull) {
  return Boolean(
    settingsOrNull &&
      typeof settingsOrNull === "object" &&
      settingsOrNull.alerts &&
      typeof settingsOrNull.alerts === "object" &&
      !Array.isArray(settingsOrNull.alerts),
  );
}

export function interfacesCapabilityFrom(settingsOrNull) {
  return Boolean(
    settingsOrNull &&
      typeof settingsOrNull === "object" &&
      settingsOrNull.interfaces &&
      typeof settingsOrNull.interfaces === "object" &&
      !Array.isArray(settingsOrNull.interfaces),
  );
}

export function exportCapabilityFrom(settingsOrNull) {
  return Boolean(
    settingsOrNull &&
      typeof settingsOrNull === "object" &&
      settingsOrNull.export &&
      typeof settingsOrNull.export === "object" &&
      !Array.isArray(settingsOrNull.export),
  );
}

export function modeCapabilityFrom(settingsOrNull) {
  return Boolean(
    settingsOrNull &&
      typeof settingsOrNull === "object" &&
      typeof settingsOrNull.mode === "string" &&
      settingsOrNull.mode.length > 0,
  );
}

// `info` is last and ALWAYS available: it is read-only status rather than
// settings, and unlike `metrics`/`thermals` it has no capability to gate on --
// each of its groups shows an empty-state line instead when the runtime reports
// nothing. ADR 0035.
const SETTINGS_TAB_ORDER = ["general", "history", "metrics", "thermals", "advanced", "info"];

export function availableSettingsTabs(metricsAvailable, thermalAvailable) {
  return SETTINGS_TAB_ORDER.filter((tab) => {
    if (tab === "metrics") return Boolean(metricsAvailable);
    if (tab === "thermals") return Boolean(thermalAvailable);
    return true;
  });
}

export function resolveSettingsTab(requested, availableTabs) {
  return Array.isArray(availableTabs) && availableTabs.includes(requested) ? requested : "general";
}

export function moveSettingsTab(current, key, availableTabs) {
  if (!Array.isArray(availableTabs) || availableTabs.length === 0) return "general";
  if (key === "Home") return availableTabs[0];
  if (key === "End") return availableTabs.at(-1);
  const currentIndex = Math.max(0, availableTabs.indexOf(current));
  if (key === "ArrowLeft") {
    return availableTabs[(currentIndex - 1 + availableTabs.length) % availableTabs.length];
  }
  if (key === "ArrowRight") return availableTabs[(currentIndex + 1) % availableTabs.length];
  return resolveSettingsTab(current, availableTabs);
}

/**
 * Which of the controls a settings save depends on cannot be trusted to hold
 * what the user is looking at.
 *
 * A DETACHED input still answers `.value` — with whatever it held when it left
 * the document — and a missing one silently yields a fallback default. Either
 * one makes a save write data the form is not showing, with no exception, no
 * failed request and no visible symptom until someone notices their settings
 * are wrong. Settings panels are therefore hidden and never unmounted
 * (ADR 0033), but that is a convention, and a convention is not a guarantee.
 * This turns it into something the save path CHECKS.
 *
 * `entries` are `{ name, node }`. A node is trusted ONLY when it reports
 * `isConnected === true` — not merely when it is non-null, because "still
 * referenced but no longer in the page" is the whole failure being caught.
 */
export function brokenSettingsControls(entries) {
  const broken = [];
  for (const entry of Array.isArray(entries) ? entries : []) {
    const name = typeof entry?.name === "string" && entry.name.length > 0 ? entry.name : "(unnamed control)";
    const node = entry?.node;
    if (node === null || node === undefined) broken.push({ name, reason: "missing" });
    else if (node.isConnected !== true) broken.push({ name, reason: "detached" });
  }
  return broken;
}

/**
 * Turn that into the message the user sees. It has to say three things: that
 * nothing was saved, which settings could not be read, and what to do — a bare
 * "save failed" would leave someone retrying into the same silent corruption.
 */
export function settingsIntegrityErrors(broken) {
  if (!Array.isArray(broken) || broken.length === 0) return [];
  const named = (reason) => broken.filter((entry) => entry.reason === reason).map((entry) => entry.name);
  const detached = named("detached");
  const missing = named("missing");
  const parts = [];
  if (detached.length > 0) parts.push(`removed from the page after it loaded (${detached.join(", ")})`);
  if (missing.length > 0) parts.push(`never present on the page (${missing.join(", ")})`);
  const plural = broken.length === 1;
  return [
    `Nothing was saved: ${broken.length} setting${plural ? "" : "s"} could not be read — ${parts.join("; ")}. ` +
      `Saving now would have written a stale or default value for ${plural ? "it" : "them"}. Reload the dashboard.`,
  ];
}

/**
 * Resolve a selection inside ONE tablist row.
 *
 * Deliberately not `resolveSettingsTab`: that falls back to the literal
 * "general", which is a PRIMARY tab name and meaningless inside a secondary
 * row. A row falls back to its own first member, or to null when it is empty
 * (the Metrics row is empty until the daemon's registry has been fetched).
 */
export function resolveTabInRow(requested, names) {
  if (!Array.isArray(names) || names.length === 0) return null;
  return names.includes(requested) ? requested : names[0];
}

/**
 * Move within ONE tablist row. Arrows wrap inside the row and never leave it:
 * the settings dialog nests a secondary tablist inside a primary one, and the
 * two are separate keyboard scopes (ADR 0033). Returns null for an empty row.
 */
export function moveWithinTabRow(current, key, names) {
  if (!Array.isArray(names) || names.length === 0) return null;
  if (key === "Home") return names[0];
  if (key === "End") return names.at(-1);
  const currentIndex = Math.max(0, names.indexOf(current));
  if (key === "ArrowLeft") return names[(currentIndex - 1 + names.length) % names.length];
  if (key === "ArrowRight") return names[(currentIndex + 1) % names.length];
  return resolveTabInRow(current, names);
}

/**
 * A DOM-id-safe key for a metric family. Family strings arrive from the
 * daemon's registry, so they are data, not literals: they are folded to
 * [a-z0-9-] before they reach an `id` or an `aria-controls`. Distinct families
 * that fold to the same key are disambiguated by suffix rather than allowed to
 * collide, because a duplicate id would silently point two tabs at one panel.
 */
export function metricFamilyKeys(families) {
  const used = new Set();
  return (Array.isArray(families) ? families : []).map((family) => {
    const base =
      String(family ?? "")
        .toLowerCase()
        .replace(/[^a-z0-9]+/gu, "-")
        .replace(/^-+|-+$/gu, "") || "other";
    let key = base;
    let suffix = 2;
    while (used.has(key)) key = `${base}-${suffix++}`;
    used.add(key);
    return key;
  });
}

export function groupMetricRegistry(metrics) {
  const groups = [];
  const byFamily = new Map();
  for (const metric of Array.isArray(metrics) ? metrics : []) {
    const family = typeof metric?.family === "string" && metric.family.length > 0 ? metric.family : "Other";
    let group = byFamily.get(family);
    if (!group) {
      group = { family, metrics: [] };
      byFamily.set(family, group);
      groups.push(group);
    }
    group.metrics.push(metric);
  }
  return groups;
}

export function disabledMetricsFromSelection(metrics, enabledNames, unknownDisabledNames) {
  const enabled = enabledNames instanceof Set ? enabledNames : new Set(enabledNames ?? []);
  const unknown = Array.isArray(unknownDisabledNames) ? [...unknownDisabledNames] : [];
  const disabledKnown = (Array.isArray(metrics) ? metrics : [])
    .map((metric) => metric?.name)
    .filter((name) => typeof name === "string" && !enabled.has(name));
  return [...unknown, ...disabledKnown];
}

export function advancedDocumentApplyAllowed(currentText, validatedText, validationSucceeded) {
  return validationSucceeded === true && validatedText !== null && currentText === validatedText;
}

export function settingsPutPayload(
  settings,
  retentionLadderAvailable,
  otelAvailable = retentionLadderAvailable,
  thermalAvailable = false,
  alertsAvailable = false,
  interfacesAvailable = false,
  exportAvailable = false,
  modeAvailable = false,
) {
  const payload = { ...settings };
  if (!alertsAvailable) delete payload.alerts;
  if (!interfacesAvailable) delete payload.interfaces;
  if (!exportAvailable) delete payload.export;
  if (!modeAvailable) delete payload.mode;
  if (!retentionLadderAvailable) delete payload.retentionLadder;
  if (!otelAvailable) delete payload.otel;
  if (thermalAvailable) {
    payload.thermal = {
      enabled: Boolean(settings?.thermal?.enabled),
      extraChips: Array.isArray(settings?.thermal?.extraChips) ? [...settings.thermal.extraChips] : [],
    };
  } else {
    delete payload.thermal;
    delete payload.driveTemps;
    delete payload.fans;
  }
  return payload;
}

const THERMAL_CHIP_ERROR = "thermal.extraChips entries must match ^[a-z0-9_]{1,32}$";
const THERMAL_CHIP_COUNT_ERROR = "thermal.extraChips accepts at most 16 chip names";
export const THERMAL_RESERVED_CHIP_ERROR =
  "thermal.extraChips must not name a chip already reported elsewhere: amdgpu, i915";
const THERMAL_RESERVED_CHIPS = new Set(["amdgpu", "i915", "nvme"]);

function thermalChipDuplicateError(chip) {
  return `thermal.extraChips contains duplicate chip name "${chip}"`;
}

export function validateThermalSettings(thermal) {
  const extraChips = Array.isArray(thermal?.extraChips) ? thermal.extraChips : [];
  if (extraChips.length > 16) return [THERMAL_CHIP_COUNT_ERROR];

  const seen = new Set();
  for (const chip of extraChips) {
    if (typeof chip !== "string" || !/^[a-z0-9_]{1,32}$/u.test(chip)) return [THERMAL_CHIP_ERROR];
    if (chip === "nvme") return ["Use driveTemps.nvme instead of thermal.extraChips for nvme"];
    if (THERMAL_RESERVED_CHIPS.has(chip)) return [THERMAL_RESERVED_CHIP_ERROR];
    if (seen.has(chip)) return [thermalChipDuplicateError(chip)];
    seen.add(chip);
  }
  return [];
}

export function validateFanSettings(fans) {
  const chips = Array.isArray(fans?.chips) ? fans.chips : [];
  if (fans?.enabled && chips.length === 0) return ["Enter at least one hwmon chip to collect fans."];
  if (chips.length > 16) return ["fans.chips accepts at most 16 chip names"];
  if (chips.some((chip) => typeof chip !== "string" || !/^[a-z0-9_]{1,32}$/u.test(chip))) {
    return ["fans.chips entries must match ^[a-z0-9_]{1,32}$"];
  }
  if (new Set(chips).size !== chips.length) return ["fans.chips must contain distinct chip names"];
  return [];
}

export function parseThermalExtraChips(text) {
  return String(text ?? "")
    .split(/[,\r\n]+/u)
    .map((chip) => chip.trim())
    .filter((chip) => chip.length > 0);
}

export function formatThermalExtraChips(extraChips) {
  return Array.isArray(extraChips) ? extraChips.join("\n") : "";
}

// Mirrors tinytop-store/src/env_names.rs: a setting may only name one of
// TinyTop's own variables.
const TINYTOP_ENV_NAME = /^TINYTOP_[A-Z0-9_]+$/u;

const ALERT_URL_ERROR =
  "alerts.webhookUrl must be an http:// or https:// URL with a host and without credentials";
const ALERT_ENV_ERROR = "alerts.headersEnvVar must match ^TINYTOP_[A-Z0-9_]+$";
export const ALERT_TICKS_RANGE = Object.freeze([1, 60]);
export const ALERT_COOLDOWN_RANGE = Object.freeze([30, 86_400]);

export function validateAlertSettings(alerts) {
  const settings = alerts && typeof alerts === "object" && !Array.isArray(alerts) ? alerts : {};
  const url = typeof settings.webhookUrl === "string" ? settings.webhookUrl : "";
  if (settings.enabled === true || url.length > 0) {
    const match = /^(?:http|https):\/\/([^/?#]*)/u.exec(url);
    if (!match || !validEndpointAuthority(match[1]) || /\s|\p{Cc}/u.test(url)) {
      return [ALERT_URL_ERROR];
    }
  }
  if (typeof settings.headersEnvVar !== "string" || !TINYTOP_ENV_NAME.test(settings.headersEnvVar)) {
    return [ALERT_ENV_ERROR];
  }
  const ticksError = rangeError(
    "alerts.consecutiveTicks",
    settings.consecutiveTicks,
    ALERT_TICKS_RANGE[0],
    ALERT_TICKS_RANGE[1],
  );
  if (ticksError) return [ticksError];
  const cooldownError = rangeError(
    "alerts.cooldownSec",
    settings.cooldownSec,
    ALERT_COOLDOWN_RANGE[0],
    ALERT_COOLDOWN_RANGE[1],
  );
  if (cooldownError) return [cooldownError];
  // Absent in documents saved by 0.32.2 and earlier; the daemon fills them in.
  for (const key of ["disks", "temperature"]) {
    if (settings[key] !== undefined && typeof settings[key] !== "boolean") {
      return [`alerts.${key} must be true or false`];
    }
  }
  return [];
}

export function describeAlertStatus(alerts) {
  if (!alerts || typeof alerts !== "object") return "";
  if (alerts.enabled !== true) return "Alerts — off";
  const target = typeof alerts.webhookTarget === "string" && alerts.webhookTarget ? alerts.webhookTarget : "-";
  let text = `Alerts → ${target} after ${alerts.consecutiveTicks} samples, cooldown ${alerts.cooldownSec} s · sent ${Number(alerts.sentCount ?? 0)} · failures ${Number(alerts.failureCount ?? 0)}`;
  const lastSent = Number(alerts.lastSentMs);
  const lastFailure = Number(alerts.lastFailureMs);
  if (Number.isFinite(lastSent)) text += ` · last sent ${formatOtelTime(lastSent)}`;
  if (Number.isFinite(lastFailure) && (!Number.isFinite(lastSent) || lastFailure > lastSent) && alerts.lastError) {
    text += ` · last error: ${alerts.lastError}`;
  }
  if (typeof alerts.headersNote === "string") text += ` · ${alerts.headersNote}`;
  return text;
}

export const EXPORT_INTERVAL_RANGE = Object.freeze([60, 86_400]);
export const EXPORT_WINDOW_RANGE = Object.freeze([60, 604_800]);
export const EXPORT_SCP_PORT_RANGE = Object.freeze([1, 65_535]);
const EXPORT_FORMATS = new Set(["jsonl", "json", "toml", "csv"]);
const EXPORT_COMPRESSIONS = new Set(["none", "gzip"]);
const EXPORT_DESTINATIONS = new Set(["local", "s3", "azure", "scp"]);
const RUNTIME_MODES = new Set(["full", "dashboard-only", "api-only", "headless"]);

export function validateRuntimeMode(mode) {
  if (typeof mode !== "string" || !RUNTIME_MODES.has(mode)) {
    return ["mode must be one of full, dashboard-only, api-only, headless"];
  }
  return [];
}

export function validateExportSettings(exportSettings) {
  const s = exportSettings && typeof exportSettings === "object" && !Array.isArray(exportSettings) ? exportSettings : {};
  const errors = [];
  const intervalErr = rangeError("export.intervalSec", s.intervalSec, EXPORT_INTERVAL_RANGE[0], EXPORT_INTERVAL_RANGE[1]);
  if (intervalErr) errors.push(intervalErr);
  const windowErr = rangeError("export.windowSec", s.windowSec, EXPORT_WINDOW_RANGE[0], EXPORT_WINDOW_RANGE[1]);
  if (windowErr) errors.push(windowErr);
  if (!EXPORT_FORMATS.has(s.format)) errors.push("export.format must be one of jsonl, json, toml, csv");
  if (!EXPORT_COMPRESSIONS.has(s.compression)) errors.push("export.compression must be one of none, gzip");
  if (!EXPORT_DESTINATIONS.has(s.destination)) errors.push("export.destination must be one of local, s3, azure, scp");
  const portErr = rangeError("export.scpPort", s.scpPort, EXPORT_SCP_PORT_RANGE[0], EXPORT_SCP_PORT_RANGE[1]);
  if (portErr) errors.push(portErr);

  for (const [label, key] of [
    ["export.s3AccessKeyEnv", "s3AccessKeyEnv"],
    ["export.s3SigningKeyEnv", "s3SigningKeyEnv"],
    ["export.azureSasEnv", "azureSasEnv"],
  ]) {
    if (typeof s[key] !== "string" || !TINYTOP_ENV_NAME.test(s[key])) {
      errors.push(`${label} must match ^TINYTOP_[A-Z0-9_]+$`);
    }
  }
  const s3Endpoint = typeof s.s3Endpoint === "string" ? s.s3Endpoint.trim() : "";
  if (s3Endpoint.length > 0) {
    const match = /^(?:http|https):\/\/([^/?#]*)/u.exec(s3Endpoint);
    if (!match || !validEndpointAuthority(match[1]) || /\s|\p{Cc}/u.test(s3Endpoint)) {
      errors.push("export.s3Endpoint must be an http:// or https:// URL with a host and without credentials");
    }
  }
  if (typeof s.scpTarget === "string" && s.scpTarget.startsWith("-")) {
    errors.push("export.scpTarget must not start with '-'");
  }
  if (typeof s.scpIdentityFile === "string" && s.scpIdentityFile.startsWith("-")) {
    errors.push("export.scpIdentityFile must not start with '-'");
  }
  if (s.enabled === true) {
    if (s.destination === "local" && String(s.localDir ?? "").trim().length === 0) {
      errors.push("export.localDir is required when export.destination is local");
    }
    if (s.destination === "s3") {
      if (s3Endpoint.length === 0) errors.push("export.s3Endpoint is required when export.destination is s3");
      if (String(s.s3Bucket ?? "").trim().length === 0) errors.push("export.s3Bucket is required when export.destination is s3");
      if (String(s.s3Region ?? "").trim().length === 0) errors.push("export.s3Region is required when export.destination is s3");
    }
    if (s.destination === "azure") {
      if (String(s.azureAccount ?? "").trim().length === 0) errors.push("export.azureAccount is required when export.destination is azure");
      if (String(s.azureContainer ?? "").trim().length === 0) errors.push("export.azureContainer is required when export.destination is azure");
    }
    if (s.destination === "scp") {
      const target = String(s.scpTarget ?? "").trim();
      if (target.length === 0 || !target.includes(":")) {
        errors.push("export.scpTarget must be in user@host:/remote/path format when export.destination is scp");
      }
    }
  }
  return errors;
}

const OTEL_PROTOCOL_ERROR = "otel.protocol must be one of http/protobuf";
const OTEL_ENDPOINT_ERROR = "otel.endpoint must be an http:// or https:// URL with a host and without credentials";
const OTEL_INTERVAL_ERROR = "otel.intervalSec must be between 5 and 3600";
const OTEL_HEADERS_ERROR = "otel.headersEnvVar must match ^TINYTOP_[A-Z0-9_]+$";
export const OTEL_HEADERS_RESERVED_ERROR =
  "otel.headersEnvVar must not be OTEL_EXPORTER_OTLP_HEADERS or OTEL_EXPORTER_OTLP_METRICS_HEADERS; tinytop reads headers only from its own variable";
const OTEL_SERVICE_ERROR = "otel.serviceName must be 1–128 characters without control characters";
const OTEL_ATTRIBUTES_ERROR =
  "otel.resourceAttributes must hold at most 32 entries with keys of at most 64 characters matching ^[a-z][a-z0-9._]*$ and values of at most 256 characters";
const OTEL_SECRET_SHAPED_KEY_ERROR =
  "otel.resourceAttributes keys must not be secret-shaped (no segment may be secret, token, password, passwd, apikey, api_key, authorization, bearer or credential)";
export const SECRET_SHAPED_KEY_WORDS = [
  "secret",
  "token",
  "password",
  "passwd",
  "apikey",
  "api_key",
  "authorization",
  "bearer",
  "credential",
];

function hasControlCharacters(value) {
  return /\p{Cc}/u.test(value);
}

function validResourceAttributeKey(key) {
  const characters = Array.from(key);
  return characters.length <= 64 && /^[a-z][a-z0-9._]*$/.test(key);
}

function secretShapedResourceAttributeKey(key) {
  return key.split(".").some((segment) =>
    SECRET_SHAPED_KEY_WORDS.includes(segment) ||
    segment.split("_").some((part) => SECRET_SHAPED_KEY_WORDS.includes(part)),
  );
}

function validResourceAttributes(attributes) {
  if (!attributes || typeof attributes !== "object" || Array.isArray(attributes)) return false;
  const entries = Object.entries(attributes);
  if (entries.length > 32) return false;
  return entries.every(([key, value]) => {
    const valueCharacters = typeof value === "string" ? Array.from(value) : [];
    return (
      validResourceAttributeKey(key) &&
      typeof value === "string" &&
      valueCharacters.length <= 256 &&
      !hasControlCharacters(value)
    );
  });
}

function validEndpointAuthority(authority) {
  if (authority.length === 0 || authority.includes("@")) return false;
  if (authority.startsWith("[")) {
    const closeBracket = authority.indexOf("]");
    return closeBracket > 1;
  }
  const portSeparator = authority.lastIndexOf(":");
  const host = portSeparator >= 0 ? authority.slice(0, portSeparator) : authority;
  return host.length > 0;
}

export function validateOtelSettings(otel) {
  const settings = otel && typeof otel === "object" && !Array.isArray(otel) ? otel : {};
  if (settings.protocol !== "http/protobuf") return [OTEL_PROTOCOL_ERROR];

  const endpoint = typeof settings.endpoint === "string" ? settings.endpoint : "";
  const endpointMatch = /^(?:http|https):\/\/([^/?#]*)/u.exec(endpoint);
  if (
    !endpointMatch ||
    !validEndpointAuthority(endpointMatch[1]) ||
    /\s|\p{Cc}/u.test(endpoint)
  ) {
    return [OTEL_ENDPOINT_ERROR];
  }

  if (!Number.isInteger(settings.intervalSec) || settings.intervalSec < 5 || settings.intervalSec > 3600) {
    return [OTEL_INTERVAL_ERROR];
  }
  if (
    settings.headersEnvVar === "OTEL_EXPORTER_OTLP_HEADERS" ||
    settings.headersEnvVar === "OTEL_EXPORTER_OTLP_METRICS_HEADERS"
  ) {
    return [OTEL_HEADERS_RESERVED_ERROR];
  }
  if (typeof settings.headersEnvVar !== "string" || !TINYTOP_ENV_NAME.test(settings.headersEnvVar)) {
    return [OTEL_HEADERS_ERROR];
  }
  if (
    typeof settings.serviceName !== "string" ||
    Array.from(settings.serviceName).length < 1 ||
    Array.from(settings.serviceName).length > 128 ||
    hasControlCharacters(settings.serviceName)
  ) {
    return [OTEL_SERVICE_ERROR];
  }
  if (!validResourceAttributes(settings.resourceAttributes)) return [OTEL_ATTRIBUTES_ERROR];
  if (Object.keys(settings.resourceAttributes).some(secretShapedResourceAttributeKey)) {
    return [OTEL_SECRET_SHAPED_KEY_ERROR];
  }
  return [];
}

export function parseResourceAttributes(text) {
  const attributes = {};
  const errors = [];
  const lines = String(text ?? "").split(/\r?\n/u);
  for (const [index, rawLine] of lines.entries()) {
    if (rawLine.trim().length === 0) continue;
    const separator = rawLine.indexOf("=");
    const lineNumber = index + 1;
    if (separator < 1) {
      errors.push(`line ${lineNumber}: expected key=value`);
      continue;
    }
    const key = rawLine.slice(0, separator).trim();
    const value = rawLine.slice(separator + 1);
    if (!validResourceAttributeKey(key) || typeof value !== "string" || Array.from(value).length > 256 || hasControlCharacters(value)) {
      errors.push(`line ${lineNumber}: ${OTEL_ATTRIBUTES_ERROR}`);
      continue;
    }
    if (secretShapedResourceAttributeKey(key)) {
      errors.push(`line ${lineNumber}: ${OTEL_SECRET_SHAPED_KEY_ERROR}`);
      continue;
    }
    if (!Object.hasOwn(attributes, key) && Object.keys(attributes).length >= 32) {
      errors.push(`line ${lineNumber}: ${OTEL_ATTRIBUTES_ERROR}`);
      continue;
    }
    attributes[key] = value;
  }
  return { attributes, errors };
}

export function formatResourceAttributes(attributes) {
  if (!attributes || typeof attributes !== "object" || Array.isArray(attributes)) return "";
  return Object.entries(attributes)
    .sort(([left], [right]) => left.localeCompare(right))
    .map(([key, value]) => `${key}=${value}`)
    .join("\n");
}

function formatOtelTime(timestampMs) {
  const timestamp = Number(timestampMs);
  if (!Number.isFinite(timestamp) || timestamp <= 0) return "-";
  return new Date(timestamp).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
}

export function describeFilesystemFreshness(snapshot, pollMs) {
  const capturedAtMs = snapshot?.filesystemsCapturedAtMs;
  const snapshotAtMs = Date.parse(snapshot?.timestamp);
  if (!Number.isFinite(capturedAtMs) || !Number.isFinite(snapshotAtMs)) return null;
  if (snapshotAtMs - capturedAtMs <= pollMs) return null;
  return `as of ${formatOtelTime(capturedAtMs)}`;
}

export function describeOtelCoverage(otel) {
  if (!otel || typeof otel !== "object" || otel.enabled !== true) return "OTel — off";
  const endpoint = typeof otel.endpoint === "string" ? otel.endpoint : "-";
  const interval = Number.isFinite(Number(otel.intervalSec)) ? Number(otel.intervalSec) : "-";
  const lastSuccess = Number(otel.lastSuccessMs);
  const lastFailure = Number(otel.lastFailureMs);
  let description = `OTel → ${endpoint} every ${interval} s · last success ${formatOtelTime(lastSuccess)} · failures ${Number(otel.failures ?? 0)}`;
  if (Number.isFinite(lastFailure) && (!Number.isFinite(lastSuccess) || lastFailure > lastSuccess) && otel.lastError) {
    description += ` · last error: ${otel.lastError}`;
  }
  if (typeof otel.headersNote === "string") description += ` · ${otel.headersNote}`;
  return description;
}

export function exportFilenameFrom(headerValue, fallback) {
  const match = typeof headerValue === "string" ? /(?:^|;)\s*filename="([^"]+)"/i.exec(headerValue) : null;
  return match?.[1] || fallback;
}

export function isValidImportPlan(plan) {
  if (!plan || typeof plan !== "object" || plan.valid !== true) return false;
  const wouldDelete = plan.wouldDelete;
  if (!wouldDelete || typeof wouldDelete !== "object" || Array.isArray(wouldDelete)) return false;
  return WOULD_DELETE_FIELDS.every((field) => {
    const value =
      OPTIONAL_WOULD_DELETE_FIELDS.has(field) && !Object.hasOwn(wouldDelete, field) ? 0 : wouldDelete[field];
    return typeof value === "number" && Number.isFinite(value) && Number.isInteger(value) && value >= 0;
  });
}

function nonZeroCount(value) {
  const count = Number(value);
  return Number.isFinite(count) && count !== 0 ? count : null;
}

export function describeImportPlan(
  plan,
  candidateLadder,
  previousSettings,
  { includeOtherChanges = true } = {},
) {
  const lines = [];
  const wouldDelete = plan?.wouldDelete ?? {};
  const addCount = (field, label, suffix = "") => {
    const count = nonZeroCount(wouldDelete[field]);
    if (count !== null) lines.push(`${count.toLocaleString()} ${label}${suffix}`);
  };

  const ladderLinesStart = lines.length;
  addCount("l1Rows", "L1 rows");
  addCount("l2Buckets", "L2 buckets");
  addCount("l3Buckets", "L3 buckets");
  addCount(
    "l4Buckets",
    "L4 buckets",
    candidateLadder?.archive?.queryable ? " (moved to the queryable archive)" : " deleted",
  );
  addCount("processFastRows", "fast process rows", " deleted");
  addCount("processSampleRows", "minute process rows", " deleted");
  addCount("fsVolumeSampleRows", "filesystem sample rows", " deleted");
  addCount("fsMountEventRows", "filesystem mount events", " deleted");
  addCount("gpuSampleRows", "GPU rows", " deleted");
  addCount("sensorSampleRows", "sensor rows", " deleted");
  addCount("ioSampleRows", "disk I/O rows", " deleted");
  addCount("netSampleRows", "network I/O rows", " deleted");

  const previousLadder = previousSettings?.retentionLadder;
  for (const tier of ["l3", "l4"]) {
    if (previousLadder?.[tier]?.enabled && !candidateLadder?.[tier]?.enabled) {
      lines.push(`${tier.toUpperCase()} disabled — its table is retained; reads fall through to the next tier`);
    }
  }
  if (previousLadder?.archive?.queryable && !candidateLadder?.archive?.queryable) {
    lines.push("queryable archive reads disabled — history-archive.sqlite is kept");
  }
  if (previousLadder?.archive?.cold && !candidateLadder?.archive?.cold) {
    lines.push("cold export stops — exported files are kept");
  }
  const ladderDescribed = lines.length > ladderLinesStart;

  if (includeOtherChanges) {
    if (Array.isArray(plan?.changedKeys) && plan.changedKeys.includes("retentionLadder") && !ladderDescribed) {
      lines.push("retention ladder changes — no stored history is affected");
    }
    const otherChangedKeys = Array.isArray(plan?.changedKeys)
      ? plan.changedKeys.filter((key) => key !== "retentionLadder")
      : [];
    if (otherChangedKeys.length > 0) lines.push(`also changes: ${otherChangedKeys.join(", ")}`);
    if (Array.isArray(plan?.warnings)) lines.push(...plan.warnings);
    if (Array.isArray(plan?.changedKeys) && plan.changedKeys.length === 0 && lines.length === 0) {
      lines.push("no settings change — the document matches the current settings");
    }
  }
  return lines;
}

function rangeError(field, value, min, max) {
  return Number.isInteger(value) && value >= min && value <= max
    ? null
    : `${field} must be between ${min} and ${max}; observed ${value}`;
}

function isAbsolutePath(path) {
  return path === "" || path.startsWith("/") || /^[A-Za-z]:[\\/]/.test(path) || path.startsWith("\\\\");
}

function enabledHorizonGrew(candidate, previous, zeroIsForever = false) {
  if (!candidate.enabled) return false;
  if (!previous.enabled) return true;
  if (zeroIsForever) {
    return (
      (candidate.keepDays === 0 && previous.keepDays !== 0) ||
      (candidate.keepDays !== 0 && previous.keepDays !== 0 && candidate.keepDays > previous.keepDays)
    );
  }
  return candidate.keepDays > previous.keepDays;
}

function growsFrom(candidate, previous) {
  return (
    candidate.l1.keepDays > previous.l1.keepDays ||
    candidate.l2.keepDays > previous.l2.keepDays ||
    enabledHorizonGrew(candidate.l3, previous.l3) ||
    enabledHorizonGrew(candidate.l4, previous.l4, true) ||
    candidate.processFastKeepHours > previous.processFastKeepHours ||
    (candidate.archive.queryable && !previous.archive.queryable) ||
    (candidate.archive.cold && !previous.archive.cold)
  );
}

export function validateRetentionLadder(ladder, previous, diskPressure) {
  const checks = [
    ["retentionLadder.l1.keepDays", ladder?.l1?.keepDays, 3, 3_650],
    ["retentionLadder.l2.keepDays", ladder?.l2?.keepDays, 7, 3_650],
    ["retentionLadder.l3.keepDays", ladder?.l3?.keepDays, 0, 3_650],
    ["retentionLadder.l4.keepDays", ladder?.l4?.keepDays, 0, 36_500],
    ["retentionLadder.detailIntervalSec", ladder?.detailIntervalSec, 15, 3_600],
    ["retentionLadder.processFastKeepHours", ladder?.processFastKeepHours, 1, 72],
    ["retentionLadder.archive.coldAfterMonths", ladder?.archive?.coldAfterMonths, 1, 120],
    ["retentionLadder.diskCheck.intervalMinutes", ladder?.diskCheck?.intervalMinutes, 5, 1_440],
  ];
  for (const [field, value, min, max] of checks) {
    const error = rangeError(field, value, min, max);
    if (error) return [error];
  }

  if (ladder.diskCheck.minFreeBytes < MIN_FREE_BYTES) {
    return [
      `retentionLadder.diskCheck.minFreeBytes must be at least ${MIN_FREE_BYTES}; observed ${ladder.diskCheck.minFreeBytes}`,
    ];
  }
  if (ladder.l3.enabled && ladder.l3.keepDays < ladder.l2.keepDays) {
    return [
      `retentionLadder.l3.keepDays must be greater than or equal to retentionLadder.l2.keepDays (${ladder.l2.keepDays}) when retentionLadder.l3.enabled is true; observed ${ladder.l3.keepDays}`,
    ];
  }
  if (ladder.l4.enabled && ladder.l4.keepDays !== 0) {
    const requiredField = ladder.l3.enabled ? "retentionLadder.l3.keepDays" : "retentionLadder.l2.keepDays";
    const requiredDays = ladder.l3.enabled ? ladder.l3.keepDays : ladder.l2.keepDays;
    if (ladder.l4.keepDays < requiredDays) {
      return [
        `retentionLadder.l4.keepDays must be 0 (forever) or greater than or equal to ${requiredField} (${requiredDays}) when retentionLadder.l4.enabled is true; observed ${ladder.l4.keepDays}`,
      ];
    }
  }
  if (ladder.archive.cold && !ladder.archive.queryable) {
    return [
      "retentionLadder.archive.cold requires retentionLadder.archive.queryable=true; observed cold=true, queryable=false",
    ];
  }
  if (!isAbsolutePath(ladder.archive.directory)) {
    return [
      `retentionLadder.archive.directory must be empty or an absolute path; observed ${JSON.stringify(ladder.archive.directory)}`,
    ];
  }

  const pressureActive = Boolean(diskPressure?.pressure);
  if (pressureActive && previous && growsFrom(ladder, previous)) {
    return [
      `disk pressure active: free ${diskPressure.freeBytes} < minFreeBytes ${diskPressure.minFreeBytes}; shrink first or free disk`,
    ];
  }
  return [];
}

export const DEFAULT_FS_CHANGE_THRESHOLD_MIB = 1_024;
export const MAX_FS_CHANGE_THRESHOLD_MIB = 102_400;
export const DEFAULT_FS_HEARTBEAT_MINUTES = 15;
export const MIN_FS_HEARTBEAT_MINUTES = 1;
export const MAX_FS_HEARTBEAT_MINUTES = 1_440;

export function validateFilesystemSettings(filesystems) {
  const thresholdBytes = filesystems?.sampleChangeThresholdBytes;
  const maxBytes = MAX_FS_CHANGE_THRESHOLD_MIB * 1024 * 1024;
  if (!Number.isInteger(thresholdBytes) || thresholdBytes < 0 || thresholdBytes > maxBytes) {
    return [
      `filesystems.sampleChangeThresholdBytes must be between 0 and ${maxBytes}; observed ${thresholdBytes}`,
    ];
  }
  const heartbeatError = rangeError(
    "filesystems.sampleHeartbeatMinutes",
    filesystems?.sampleHeartbeatMinutes,
    MIN_FS_HEARTBEAT_MINUTES,
    MAX_FS_HEARTBEAT_MINUTES,
  );
  if (heartbeatError) return [heartbeatError];
  return [];
}

/**
 * Whether a freshly polled live snapshot belongs in the CHARTED history series.
 *
 * Only the "live" window charts live samples. Every other preset shows a fixed
 * span the daemon supplied, and appending the current sample to it pushed that
 * span sideways on every poll -- and, once the hydrated window was already at
 * the render cap, evicted its oldest point per tick until the chosen range had
 * been replaced by live data.
 */
export function liveSampleEntersHistory(historyWindowKey) {
  return historyWindowKey === "live";
}

/**
 * Whether the live snapshot should still drive the tiles while a historical
 * window is charted. It should, unless the user has scrubbed to a specific
 * sample -- that selection wins, because it is what they asked to look at.
 */
export function liveSampleDrivesTiles(historyWindowKey, selectedAtMs) {
  return !liveSampleEntersHistory(historyWindowKey) && selectedAtMs === null;
}

export const STALE_SAMPLE_POLL_MULTIPLIER = 3;
export const MIN_STALE_SAMPLE_AGE_MS = 5_000;

/**
 * Decide whether the newest live sample is older than a few poll intervals and
 * should surface a visible staleness banner (T3).
 *
 * Uses `snapshot.sampler` when the Rust daemon supplies it and falls back to
 * `snapshot.timestamp` so legacy Bun and older daemons also report a stalled
 * sample instead of silently appearing live.
 */
export function evaluateSampleStaleness(snapshot, pollIntervalMs, nowMs = Date.now()) {
  const pollMs = Math.max(250, Number(snapshot?.sampler?.pollIntervalMs ?? pollIntervalMs) || 1_500);
  const thresholdMs = Math.max(MIN_STALE_SAMPLE_AGE_MS, pollMs * STALE_SAMPLE_POLL_MULTIPLIER);
  const rawSampleAt = snapshot?.sampler?.lastSampleAtMs;
  const sampleAtMs =
    rawSampleAt !== null && rawSampleAt !== undefined && Number.isFinite(Number(rawSampleAt))
      ? Number(rawSampleAt)
      : Date.parse(snapshot?.timestamp ?? "");
  const rawLag = snapshot?.sampler?.lagMs;
  const hasLag = rawLag !== null && rawLag !== undefined && Number.isFinite(Number(rawLag));
  const hasTimestamp = Number.isFinite(sampleAtMs);

  if (!hasTimestamp && !hasLag) {
    return { stale: false, ageMs: 0, lagMs: 0, thresholdMs, message: "" };
  }

  const ageMs = hasTimestamp ? Math.max(0, nowMs - sampleAtMs) : Math.max(0, Number(rawLag) + pollMs);
  const lagMs = hasLag ? Math.max(0, Number(rawLag)) : Math.max(0, ageMs - pollMs);
  if (ageMs <= thresholdMs) {
    return { stale: false, ageMs, lagMs, thresholdMs, message: "" };
  }

  const ageSec = Math.round(ageMs / 1_000);
  const pollSec = (pollMs / 1_000).toFixed(1);
  const parts = [`Sampler is behind — newest sample is ${ageSec}s old (poll interval ${pollSec}s).`];
  const rawTick = snapshot?.sampler?.lastTickDurationMs;
  if (rawTick !== null && rawTick !== undefined && Number.isFinite(Number(rawTick))) {
    parts.push(`Last tick: ${Math.round(Number(rawTick))} ms.`);
  }
  const rawMaint = snapshot?.sampler?.lastMaintenanceDurationMs;
  if (rawMaint !== null && rawMaint !== undefined && Number.isFinite(Number(rawMaint))) {
    parts.push(`Last maintenance: ${Math.round(Number(rawMaint))} ms.`);
  }
  return {
    stale: true,
    ageMs,
    lagMs,
    thresholdMs,
    message: parts.join(" "),
  };
}

export const SYSTEM_FILESYSTEM_TYPES = new Set([
  "autofs",
  "binfmt_misc",
  "bpf",
  "cgroup",
  "cgroup2",
  "configfs",
  "debugfs",
  "devpts",
  "devtmpfs",
  "efivarfs",
  "fuse.portal",
  "fusectl",
  "mqueue",
  "proc",
  "pstore",
  "securityfs",
  "squashfs",
  "sysfs",
  "tmpfs",
  "tracefs",
]);

const SYSTEM_MOUNT_ROOTS = [
  "/proc",
  "/sys",
  "/dev",
  "/run",
  "/snap",
  "/mnt/wslg",
  "/mnt/wsl",
  "/usr/lib/wsl",
  "/usr/lib/modules",
  "/Docker",
];

function matchesMountRoot(mount, root) {
  return mount === root || mount.startsWith(`${root}/`);
}

export function isSystemFilesystem(fs) {
  if (!fs) return false;
  const mount = String(fs.mount ?? "");
  if (mount === "/") return false;
  const type = String(fs.type ?? "");
  if (SYSTEM_FILESYSTEM_TYPES.has(type)) return true;
  if (SYSTEM_MOUNT_ROOTS.some((root) => matchesMountRoot(mount, root))) return true;
  if (mount.startsWith("/usr/src/linux-headers-")) return true;
  if (type === "overlay") return true;
  const sizeBytes = Number(fs.sizeBytes);
  if (Number.isFinite(sizeBytes) && sizeBytes === 0) return true;
  return false;
}

export function partitionFilesystems(filesystems, showSystem = false) {
  const source = Array.isArray(filesystems) ? filesystems : [];
  let hiddenCount = 0;
  const userMounts = [];
  for (const fs of source) {
    if (isSystemFilesystem(fs)) {
      hiddenCount += 1;
    } else {
      userMounts.push(fs);
    }
  }
  return {
    visible: showSystem ? source : userMounts,
    hiddenCount,
    totalCount: source.length,
  };
}

function formatSignedGrowthBytes(deltaBytes) {
  const abs = Math.abs(deltaBytes);
  if (!Number.isFinite(abs) || abs < 1024 * 1024) return "steady";
  const sign = deltaBytes > 0 ? "+" : "-";
  return `${sign}${formatCoverageBytes(abs)}`;
}

function formatCompactSpan(spanMs) {
  const minutes = Math.round(spanMs / 60_000);
  if (minutes < 60) return `${Math.max(1, minutes)}m`;
  const hours = Math.round(spanMs / 3_600_000);
  if (hours < 48) return `${hours}h`;
  return `${Math.round(spanMs / DAY_MS)}d`;
}

export function buildFilesystemSparklineSeries(historyRows, mount, width = 96, height = 20) {
  if (!Array.isArray(historyRows) || !mount) return null;
  const points = historyRows
    .filter(
      (row) =>
        row &&
        row.mount === mount &&
        Number.isFinite(Number(row.capturedAtMs)) &&
        Number.isFinite(Number(row.usedBytes)),
    )
    .map((row) => ({
      capturedAtMs: Number(row.capturedAtMs),
      usedBytes: Number(row.usedBytes),
      usedPercent: Number.isFinite(Number(row.usedPercent)) ? Number(row.usedPercent) : 0,
    }))
    .sort((left, right) => left.capturedAtMs - right.capturedAtMs);

  if (points.length < 2) return null;

  const first = points[0];
  const last = points[points.length - 1];
  const minTime = first.capturedAtMs;
  const maxTime = last.capturedAtMs;
  const spanMs = Math.max(0, maxTime - minTime);

  let minUsed = first.usedBytes;
  let maxUsed = first.usedBytes;
  for (const point of points) {
    if (point.usedBytes < minUsed) minUsed = point.usedBytes;
    if (point.usedBytes > maxUsed) maxUsed = point.usedBytes;
  }

  const padX = 2;
  const padY = 2;
  const innerWidth = Math.max(1, width - padX * 2);
  const innerHeight = Math.max(1, height - padY * 2);
  const valueSpan = maxUsed - minUsed;

  const polylinePoints = points
    .map((point, index) => {
      const ratioX = spanMs > 0 ? (point.capturedAtMs - minTime) / spanMs : index / (points.length - 1);
      const ratioY = valueSpan > 0 ? (point.usedBytes - minUsed) / valueSpan : 0.5;
      const x = (padX + ratioX * innerWidth).toFixed(1);
      const y = (padY + (1 - ratioY) * innerHeight).toFixed(1);
      return `${x},${y}`;
    })
    .join(" ");

  const deltaBytes = last.usedBytes - first.usedBytes;
  const growthText = formatSignedGrowthBytes(deltaBytes);
  const label = growthText === "steady" ? "steady" : `${growthText} (${formatCompactSpan(spanMs)})`;
  const direction = Math.abs(deltaBytes) < 1024 * 1024 ? "steady" : deltaBytes > 0 ? "growing" : "shrinking";

  return {
    points: polylinePoints,
    deltaBytes,
    spanMs,
    direction,
    label,
    sampleCount: points.length,
  };
}

function formatDurationMs(value) {
  if (value === null || value === undefined) return "—";
  const numeric = Number(value);
  if (!Number.isFinite(numeric) || numeric < 0) return "—";
  if (numeric >= 1_000) {
    const seconds = numeric / 1_000;
    return seconds >= 10 ? `${Math.round(seconds)} s` : `${seconds.toFixed(1)} s`;
  }
  return `${Math.round(numeric)} ms`;
}

export function describeSamplerHealth(sampler) {
  if (!sampler || typeof sampler !== "object") {
    return {
      available: false,
      tickText: "—",
      maintenanceText: "—",
      lagText: "—",
      pollText: "—",
    };
  }
  return {
    available: true,
    tickText: formatDurationMs(sampler.lastTickDurationMs),
    maintenanceText: formatDurationMs(sampler.lastMaintenanceDurationMs),
    lagText: formatDurationMs(sampler.lagMs),
    pollText: formatDurationMs(sampler.pollIntervalMs),
  };
}

export function formatRateBytesPerSec(bytesPerSec) {
  const numeric = Number(bytesPerSec);
  if (!Number.isFinite(numeric) || numeric < 0) return "—";
  if (numeric === 0) return "0 B/s";
  const units = ["B/s", "KiB/s", "MiB/s", "GiB/s", "TiB/s"];
  let value = numeric;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value >= 10 || unit === 0 ? 0 : 1)} ${units[unit]}`;
}

function formatCompactRate(value, suffix) {
  const numeric = Number(value);
  if (!Number.isFinite(numeric) || numeric < 0) return `— ${suffix}`;
  if (numeric >= 100) return `${Math.round(numeric)} ${suffix}`;
  if (numeric >= 10) return `${numeric.toFixed(1)} ${suffix}`;
  return `${numeric.toFixed(numeric === 0 ? 0 : 1)} ${suffix}`;
}

export function describeIoSummary(snapshot) {
  const disk = snapshot?.diskIo;
  const hasDisk =
    disk &&
    typeof disk === "object" &&
    Number.isFinite(Number(disk.readBytesPerSec)) &&
    Number.isFinite(Number(disk.writeBytesPerSec));
  const diskTotal = hasDisk ? Number(disk.readBytesPerSec) + Number(disk.writeBytesPerSec) : null;
  const diskValue = hasDisk ? formatRateBytesPerSec(diskTotal) : "—";
  const diskDetail = hasDisk
    ? `R ${formatRateBytesPerSec(disk.readBytesPerSec)} · W ${formatRateBytesPerSec(disk.writeBytesPerSec)} · ${formatCompactRate(Number(disk.readIops ?? 0) + Number(disk.writeIops ?? 0), "IOPS")}`
    : "No disk I/O data";

  const net = snapshot?.networkIo;
  const hasNet =
    net &&
    typeof net === "object" &&
    Number.isFinite(Number(net.rxBytesPerSec)) &&
    Number.isFinite(Number(net.txBytesPerSec));
  const netTotal = hasNet ? Number(net.rxBytesPerSec) + Number(net.txBytesPerSec) : null;
  const networkValue = hasNet ? formatRateBytesPerSec(netTotal) : "—";
  const networkDetail = hasNet
    ? `RX ${formatRateBytesPerSec(net.rxBytesPerSec)} · TX ${formatRateBytesPerSec(net.txBytesPerSec)} · ${formatCompactRate(Number(net.rxPacketsPerSec ?? 0) + Number(net.txPacketsPerSec ?? 0), "pkt/s")}`
    : "No network I/O data";

  return {
    diskValue,
    diskDetail,
    networkValue,
    networkDetail,
  };
}

export const LAYOUT_MODES = Object.freeze(["standard", "bento", "mission", "wallboard"]);
export const ALERT_COLUMN_OPTIONS = Object.freeze(["1", "2", "3"]);
export const ALERT_SPEED_OPTIONS = Object.freeze(["priority", "fast", "manual"]);
export const ROLLING_INTERVAL_OPTIONS = Object.freeze(["0", "6", "10", "15", "30"]);

export const ALERT_SPEED_DWELL_MS = Object.freeze({
  priority: Object.freeze({ crit: 10_000, warn: 6_000, watch: 4_000 }),
  fast: Object.freeze({ crit: 5_000, warn: 3_000, watch: 2_000 }),
  manual: null,
});

export function isCockpitLayout(layout) {
  return layout === "bento" || layout === "mission" || layout === "wallboard";
}

export function effectiveAlertColumns(preferredCols, viewportWidth) {
  const pref = Math.max(1, Math.min(3, Math.round(Number(preferredCols) || 3)));
  const width = Number(viewportWidth);
  if (Number.isFinite(width) && width > 0) {
    if (width <= 760) return 1;
    if (width <= 1120) return Math.min(pref, 2);
  }
  return pref;
}

export function alertDwellMs(severity, speedPreset = "priority") {
  if (speedPreset === "manual") return null;
  const table = ALERT_SPEED_DWELL_MS[speedPreset] ?? ALERT_SPEED_DWELL_MS.priority;
  if (!table) return null;
  return table[severity] ?? table.watch;
}

const ALERT_SEV_RANK = Object.freeze({ crit: 3, warn: 2, watch: 1 });

export function deriveStatusAlerts(snapshot, thresholds = {}, options = {}) {
  const alerts = [];
  if (options.staleMessage) {
    alerts.push({
      id: "sampler-stale",
      sev: "crit",
      label: "Stale data",
      title: "Telemetry Stream Interrupted",
      detail: String(options.staleMessage),
      metric: "STALE",
      targetSection: "overview",
      score: 1000,
    });
  }
  if (!snapshot || typeof snapshot !== "object") return alerts;

  const cpuWarn = Number(thresholds.cpuWarn ?? 80);
  const cpuCrit = Number(thresholds.cpuCritical ?? 95);
  const memWarn = Number(thresholds.memoryWarn ?? 85);
  const memCrit = Number(thresholds.memoryCritical ?? 95);
  const diskWarn = Number(thresholds.diskWarn ?? 85);
  const diskCrit = Number(thresholds.diskCritical ?? 95);
  const loadWarn = Number(thresholds.loadWarn ?? 80);
  const loadCrit = Number(thresholds.loadCritical ?? 100);
  const psiWarn = Number(thresholds.pressureWarn ?? 10);
  const psiCrit = Number(thresholds.pressureCritical ?? 25);

  const cpuPct = Number(snapshot.cpu?.usagePercent);
  if (Number.isFinite(cpuPct) && cpuPct >= cpuWarn) {
    const isCrit = cpuPct >= cpuCrit;
    alerts.push({
      id: "cpu-usage",
      sev: isCrit ? "crit" : "warn",
      label: `CPU ${Math.round(cpuPct)}%`,
      title: isCrit ? "CPU Saturation" : "Elevated CPU Usage",
      detail: `${cpuPct.toFixed(1)}% across ${snapshot.cpu?.cores ?? "?"} cores (${isCrit ? `≥ ${cpuCrit}% crit` : `≥ ${cpuWarn}% warn`})`,
      metric: `${cpuPct.toFixed(1)}%`,
      targetSection: "processes",
      score: (isCrit ? 300 : 200) + cpuPct,
    });
  }

  const memPct = Number(snapshot.memory?.usedPercent);
  if (Number.isFinite(memPct) && memPct >= memWarn) {
    const isCrit = memPct >= memCrit;
    alerts.push({
      id: "ram-usage",
      sev: isCrit ? "crit" : "warn",
      label: `RAM ${Math.round(memPct)}%`,
      title: isCrit ? "Memory Critical" : "High Memory Usage",
      detail: `${memPct.toFixed(0)}% RAM in use (${isCrit ? `≥ ${memCrit}% crit` : `≥ ${memWarn}% warn`})`,
      metric: `${memPct.toFixed(0)}%`,
      targetSection: "processes",
      score: (isCrit ? 300 : 200) + memPct,
    });
  }

  const swapTotal = Number(snapshot.swap?.totalBytes ?? 0);
  const swapPct = Number(snapshot.swap?.usedPercent);
  if (swapTotal > 0 && Number.isFinite(swapPct) && swapPct >= 35) {
    const sev = swapPct >= 80 ? "crit" : swapPct >= 55 ? "warn" : "watch";
    alerts.push({
      id: "swap-usage",
      sev,
      label: `Swap ${Math.round(swapPct)}%`,
      title: sev === "crit" ? "Heavy Swap Pressure" : sev === "warn" ? "Elevated Swap Usage" : "Swap Usage Climbing",
      detail: `${swapPct.toFixed(0)}% swap active while RAM is at ${Number.isFinite(memPct) ? `${memPct.toFixed(0)}%` : "—"}`,
      metric: `${swapPct.toFixed(0)}%`,
      targetSection: "overview",
      score: ALERT_SEV_RANK[sev] * 100 + swapPct * 0.8,
    });
  }

  const cores = Math.max(1, Number(snapshot.cpu?.cores ?? 1));
  const loadOne = Number(snapshot.load?.one);
  if (Number.isFinite(loadOne)) {
    const loadPct = (loadOne / cores) * 100;
    if (loadPct >= loadWarn) {
      const isCrit = loadPct >= loadCrit;
      alerts.push({
        id: "load-capacity",
        sev: isCrit ? "crit" : "warn",
        label: `Load ${loadOne.toFixed(1)}`,
        title: isCrit ? "CPU Queue Overloaded" : "High System Load",
        detail: `1m load ${loadOne.toFixed(2)} / ${cores} cores (${loadPct.toFixed(0)}% capacity)`,
        metric: `${loadPct.toFixed(0)}%`,
        targetSection: "overview",
        score: (isCrit ? 290 : 190) + Math.min(100, loadPct),
      });
    }
  }

  const sensors = [];
  const worstDriveChannels = new Map();
  for (const sensor of displaySensors(snapshot)) {
    if (!isTemperatureSensor(sensor) || !Number.isFinite(sensor.value)) continue;
    const drive = driveKey(sensor);
    if (!drive) sensors.push(sensor);
    else if (!worstDriveChannels.has(drive) || sensorHeadroomC(sensor) < sensorHeadroomC(worstDriveChannels.get(drive))) {
      worstDriveChannels.set(drive, sensor);
    }
  }
  sensors.push(...worstDriveChannels.values());
  const historyMap = options.thermalHistory;
  const thermalAlerts = [];
  for (const sensor of sensors) {
    const temp = Number(sensor.value);
    const limits = sensorEffectiveLimits(sensor);
    const tier = sensorHeadroomTier(sensor);
    const headroom = sensorHeadroomC(sensor);
    const key = sensorIdentityKey(sensor);
    const rate = historyMap instanceof Map ? sensorRatePerMin(historyMap.get(key)) : null;
    if (tier === "critical" || tier === "hot" || (tier === "warm" && Number.isFinite(rate) && rate >= 3)) {
      const sev = tier === "critical" ? "crit" : tier === "hot" ? "warn" : "watch";
      const label = sensor.label || sensor.id || "Sensor";
      const rateSuffix = Number.isFinite(rate) && Math.abs(rate) >= 0.5
        ? ` · ${rate > 0 ? "+" : ""}${rate.toFixed(1)}°/m`
        : "";
      const headroomText = headroom <= 0
        ? `over ${Math.round(limits.crit)}°C crit`
        : `${Math.round(headroom)}°C headroom left`;
      thermalAlerts.push({
        id: `thermal-${driveKey(sensor) ?? key}`,
        sev,
        label: `${label} ${Math.round(temp)}°C`,
        title: sev === "crit" ? `${label} · Over Critical` : sev === "warn" ? `${label} · Running Hot` : `${label} · Warming Fast`,
        detail: `${classifySensorSubsystem(sensor)} · ${headroomText}${rateSuffix}`,
        metric: `${temp.toFixed(1)}°C`,
        targetSection: "thermals",
        score: ALERT_SEV_RANK[sev] * 100 + Math.max(0, 40 - headroom),
      });
    }
  }
  thermalAlerts.sort((a, b) => b.score - a.score);
  alerts.push(...thermalAlerts.slice(0, 3));

  const gpus = Array.isArray(snapshot.gpus) ? snapshot.gpus : [];
  for (const gpu of gpus) {
    const gTemp = Number(gpu?.temperatureC);
    const gBusy = Number(gpu?.busyPercent);
    if (Number.isFinite(gTemp) && gTemp >= 85) {
      const isCrit = gTemp >= 92;
      alerts.push({
        id: `gpu-${gpu.id || gpu.name || "0"}`,
        sev: isCrit ? "crit" : "warn",
        label: `GPU ${Math.round(gTemp)}°C`,
        title: `${gpu.name || "GPU"} · ${isCrit ? "Critical Temp" : "High Temp"}`,
        detail: Number.isFinite(gBusy) ? `${gBusy.toFixed(0)}% busy at ${gTemp.toFixed(0)}°C` : `Measured ${gTemp.toFixed(0)}°C`,
        metric: `${gTemp.toFixed(0)}°C`,
        targetSection: "gpu",
        score: (isCrit ? 295 : 195) + gTemp,
      });
    }
  }

  const filesystems = Array.isArray(snapshot.filesystems) ? snapshot.filesystems : [];
  for (const fs of filesystems) {
    if (!fs || isSystemFilesystem(fs)) continue;
    const used = Number(fs.usedPercent);
    if (!Number.isFinite(used)) continue;
    if (used >= diskWarn) {
      const isCrit = used >= diskCrit;
      alerts.push({
        id: `fs-${fs.mount}`,
        sev: isCrit ? "crit" : "warn",
        label: `${fs.mount} ${Math.round(used)}%`,
        title: `${fs.mount} · ${isCrit ? "Nearly Full" : "High Disk Usage"}`,
        detail: `${used.toFixed(0)}% used on ${fs.device || fs.mount} (${isCrit ? `≥ ${diskCrit}% crit` : `≥ ${diskWarn}% warn`})`,
        metric: `${used.toFixed(0)}%`,
        targetSection: "filesystem",
        score: (isCrit ? 285 : 185) + used,
      });
    } else if (used >= Math.max(70, diskWarn - 10)) {
      alerts.push({
        id: `fs-${fs.mount}`,
        sev: "watch",
        label: `${fs.mount} ${Math.round(used)}%`,
        title: `${fs.mount} · Approaching Warning`,
        detail: `${used.toFixed(0)}% used on ${fs.device || fs.mount}`,
        metric: `${used.toFixed(0)}%`,
        targetSection: "filesystem",
        score: 100 + used * 0.5,
      });
    }
  }

  const pressure = snapshot.pressure;
  if (pressure && typeof pressure === "object") {
    for (const [kind, label] of [["cpu", "CPU PSI"], ["memory", "Memory PSI"], ["io", "I/O PSI"]]) {
      const val = Number(pressure[kind]?.someAvg10);
      if (Number.isFinite(val) && val >= psiWarn) {
        const isCrit = val >= psiCrit;
        alerts.push({
          id: `psi-${kind}`,
          sev: isCrit ? "crit" : "warn",
          label: `${label} ${val.toFixed(1)}%`,
          title: `${label} Stall Detected`,
          detail: `some avg10 ${val.toFixed(1)}% (${isCrit ? `≥ ${psiCrit}% crit` : `≥ ${psiWarn}% warn`})`,
          metric: `${val.toFixed(1)}%`,
          targetSection: "pressure",
          score: (isCrit ? 280 : 180) + val,
        });
      }
    }
  }

  alerts.sort((left, right) => {
    const rankDiff = (ALERT_SEV_RANK[right.sev] ?? 0) - (ALERT_SEV_RANK[left.sev] ?? 0);
    if (rankDiff !== 0) return rankDiff;
    return (right.score ?? 0) - (left.score ?? 0);
  });
  return alerts;
}

export function paginateStatusAlerts(alerts, columns = 3, speedPreset = "priority") {
  const list = Array.isArray(alerts) ? alerts : [];
  const size = Math.max(1, Math.min(3, Math.round(Number(columns) || 1)));
  const pages = [];
  for (let index = 0; index < list.length; index += size) {
    const items = list.slice(index, index + size);
    const severity = items.some((a) => a.sev === "crit")
      ? "crit"
      : items.some((a) => a.sev === "warn")
        ? "warn"
        : "watch";
    pages.push({
      items,
      severity,
      dwellMs: alertDwellMs(severity, speedPreset),
      startIndex: index,
      endIndex: index + items.length - 1,
    });
  }
  return pages;
}

export const SETTINGS_TOKEN_HEADER = "X-TinyTop-Token";
export const SETTINGS_TOKEN_CANCELLED = "The settings token was not entered.";
const SETTINGS_TOKEN_REQUIRED_CODE = "settings_token_required";

// `code` separates the daemon's refusal from the 401 of a proxy in front of it.
async function isSettingsTokenRefusal(response) {
  if (response.status !== 401) return false;
  const body = await response.clone().json().catch(() => null);
  return body?.code === SETTINGS_TOKEN_REQUIRED_CODE;
}

// Sends a settings request with the saved token (ADR 0046). When the daemon
// refuses it, asks for a token and sends the request again until one is
// accepted, and saves that one. Cancelling returns the refusal with a message
// for the person at the dashboard, because the daemon's own one tells API
// clients to send a header. A 503 (no usable token on the daemon's side)
// is returned as it is, because no answer to the question could help.
export function createSettingsFetch({ send, readToken, saveToken, askToken }) {
  return async (url, init = {}, onAttempt) => {
    let token = readToken();
    let entered = false;
    for (;;) {
      const headers = new Headers(init.headers);
      if (token) headers.set(SETTINGS_TOKEN_HEADER, token);
      onAttempt?.();
      const response = await send(url, { ...init, headers });
      if (!(await isSettingsTokenRefusal(response))) {
        if (entered) saveToken(token);
        return response;
      }
      init.signal?.throwIfAborted();
      const next = await askToken({ rejected: Boolean(token) });
      if (!next) {
        return Response.json(
          { error: SETTINGS_TOKEN_CANCELLED, code: SETTINGS_TOKEN_REQUIRED_CODE },
          { status: response.status },
        );
      }
      token = next;
      entered = true;
    }
  };
}
