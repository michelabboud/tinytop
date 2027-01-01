import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";
import * as rules from "../agent/assets/dashboard/ladder-rules.js";

const sheepSensors = [
  { chip: "coretemp", kind: "temp", label: "Package id 0", value: 54, max: 105, crit: 105 },
  { chip: "coretemp", kind: "temp", label: "Core 0", value: 51, max: 105, crit: 105 },
  { chip: "coretemp", kind: "temp", label: "Core 1", value: 52, max: 105, crit: 105 },
  { chip: "coretemp", kind: "temp", label: "Core 2", value: 53, max: 105, crit: 105 },
  { chip: "coretemp", kind: "temp", label: "Core 3", value: 50, max: 105, crit: 105 },
];

function extractFunction(source: string, name: string): string {
  const start = source.indexOf(`function ${name}(`);
  if (start < 0) throw new Error(`${name} not found in app.js`);
  const bodyStart = source.indexOf("{", start);
  let depth = 0;
  for (let index = bodyStart; index < source.length; index += 1) {
    if (source[index] === "{") depth += 1;
    if (source[index] === "}") depth -= 1;
    if (depth === 0) return source.slice(start, index + 1);
  }
  throw new Error(`${name} body is incomplete`);
}

class FakeStyle {
  values = new Map<string, string>();

  setProperty(name: string, value: string): void {
    this.values.set(name, value);
  }
}

class FakeElement {
  readonly tagName: string;
  readonly style = new FakeStyle();
  readonly dataset: Record<string, string> = {};
  readonly attributes = new Map<string, string>();
  readonly classes = new Set<string>();
  readonly classList = {
    toggle: (name: string, force?: boolean) => {
      const add = force === undefined ? !this.classes.has(name) : Boolean(force);
      if (add) this.classes.add(name);
      else this.classes.delete(name);
      return add;
    },
  };
  children: FakeElement[] = [];
  className = "";
  hidden = false;
  textContent = "";
  title = "";
  type = "";

  constructor(tagName = "div") {
    this.tagName = tagName;
  }

  append(...children: FakeElement[]): void {
    this.children.push(...children);
  }

  replaceChildren(...children: FakeElement[]): void {
    this.children = children;
  }

  setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
    if (name === "class") this.className = value;
  }
}

function descendants(node: FakeElement): FakeElement[] {
  return node.children.flatMap((child) => [child, ...descendants(child)]);
}

function withClass(node: FakeElement, className: string): FakeElement[] {
  return descendants(node).filter((child) => child.className.split(/\s+/u).includes(className));
}

function thermalRenderer(overrides: Record<string, unknown> = {}) {
  const source = readFileSync("agent/assets/dashboard/app.js", "utf8");
  const panel = new FakeElement("section");
  const summary = new FakeElement("p");
  const count = new FakeElement("span");
  const body = new FakeElement("div");
  const barLegend = new FakeElement("div");
  const groups = new FakeElement("div");
  const fanCards = new FakeElement("div");
  const collapseButton = new FakeElement("button");
  const cardsModeButton = new FakeElement("button");
  cardsModeButton.dataset.thermalMode = "cards";
  const groupedModeButton = new FakeElement("button");
  groupedModeButton.dataset.thermalMode = "grouped";
  const trendsModeButton = new FakeElement("button");
  trendsModeButton.dataset.thermalMode = "trends";
  const arcsModeButton = new FakeElement("button");
  arcsModeButton.dataset.thermalMode = "arcs";
  const ledsModeButton = new FakeElement("button");
  ledsModeButton.dataset.thermalMode = "leds";
  const headroomSortButton = new FakeElement("button");
  headroomSortButton.dataset.thermalSort = "headroom";
  const tempSortButton = new FakeElement("button");
  tempSortButton.dataset.thermalSort = "temp";
  const expandWrap = new FakeElement("div");
  const expandButton = new FakeElement("button");
  const elements = {
    thermalPanel: panel,
    thermalSummary: summary,
    thermalCount: count,
    thermalBody: body,
    thermalBarLegend: barLegend,
    thermalGroups: groups,
    fanCards,
    fanReadings: new FakeElement("section"),
    thermalCollapseButton: collapseButton,
    thermalModeButtons: [cardsModeButton, groupedModeButton, trendsModeButton, arcsModeButton, ledsModeButton],
    thermalSortButtons: [headroomSortButton, tempSortButton],
    thermalExpandWrap: expandWrap,
    thermalExpandButton: expandButton,
  };
  const state = {
    daemonSettings: { enabledSections: { overview: true } },
    thermalViewMode: "cards",
    thermalSortMode: "headroom",
    thermalCollapsed: false,
    thermalShowAll: false,
    thermalExpandedGroups: new Set<string>(),
    thermalExpandedInitialized: false,
    thermalHistory: new Map<string, Array<{ atMs: number; value: number }>>(),
    thermalSessionMax: new Map<string, number>(),
    renderedSensors: [] as unknown[],
    ...overrides,
  };
  const document = {
    createElement: (tagName: string) => new FakeElement(tagName),
    createElementNS: (_ns: string, tagName: string) => new FakeElement(tagName),
  };
  const setText = (node: FakeElement | undefined, value: string) => {
    if (node) node.textContent = value;
  };
  const render = new Function(
    "elements",
    "state",
    "document",
    "setText",
    "isTemperatureSensor",
    "formatFanValue",
    "classifySensorSubsystem",
    "formatSensorThreshold",
    "formatSensorValue",
    "groupSensorsForDisplay",
    "isCoreLikeSensor",
    "sensorEffectiveLimits",
    "sensorHeadroomC",
    "sensorHeadroomTier",
    "sensorIdentityKey",
    "sensorRatePerMin",
    "sensorScalePercent",
    "sensorSeverity",
    "sensorThermalTierLabel",
    "shortCoreLabel",
    "sortSensorsByTemperature",
    "sortSensorsForView",
    "summarizeSensors",
    "THERMAL_TOP_CARD_LIMIT",
    "THERMAL_HISTORY_MAX_POINTS",
    `${extractFunction(source, "buildFanCard")}; ${extractFunction(source, "renderThermals")}; return renderThermals;`,
  )(
    elements,
    state,
    document,
    setText,
    rules.isTemperatureSensor,
    rules.formatFanValue,
    rules.classifySensorSubsystem,
    rules.formatSensorThreshold,
    rules.formatSensorValue,
    rules.groupSensorsForDisplay,
    rules.isCoreLikeSensor,
    rules.sensorEffectiveLimits,
    rules.sensorHeadroomC,
    rules.sensorHeadroomTier,
    rules.sensorIdentityKey,
    rules.sensorRatePerMin,
    rules.sensorScalePercent,
    rules.sensorSeverity,
    rules.sensorThermalTierLabel,
    rules.shortCoreLabel,
    rules.sortSensorsByTemperature,
    rules.sortSensorsForView,
    rules.summarizeSensors,
    rules.THERMAL_TOP_CARD_LIMIT,
    40,
  ) as (sensors?: unknown[], options?: Record<string, unknown>) => void;
  return {
    render,
    fanCards,
    panel,
    summary,
    count,
    body,
    barLegend,
    groups,
    collapseButton,
    cardsModeButton,
    groupedModeButton,
    trendsModeButton,
    arcsModeButton,
    ledsModeButton,
    expandWrap,
    expandButton,
    state,
  };
}

describe("dashboard thermal formatting rules", () => {
  test("detects thermal capability only from a non-array settings block", () => {
    expect(rules.thermalCapabilityFrom(null)).toBe(false);
    expect(rules.thermalCapabilityFrom({})).toBe(false);
    expect(rules.thermalCapabilityFrom({ thermal: null })).toBe(false);
    expect(rules.thermalCapabilityFrom({ thermal: [] })).toBe(false);
    expect(rules.thermalCapabilityFrom({ thermal: {} })).toBe(true);
  });

  test("formats finite sensor values to one decimal and unknown values as an em dash", () => {
    expect(rules.formatSensorValue(54)).toBe("54.0 °C");
    expect(rules.formatSensorValue(null)).toBe("—");
    expect(rules.formatSensorValue(undefined)).toBe("—");
    expect(rules.formatSensorValue(Number.NaN)).toBe("—");
  });

  test("formats only present integer thresholds", () => {
    expect(rules.formatSensorThreshold(undefined, undefined)).toBe("");
    expect(rules.formatSensorThreshold(105, undefined)).toBe("max 105 °C");
    expect(rules.formatSensorThreshold(undefined, 105)).toBe("crit 105 °C");
    expect(rules.formatSensorThreshold(105, 105)).toBe("max 105 °C · crit 105 °C");
    expect(rules.formatSensorThreshold(91, 105)).toBe("max 91 °C · crit 105 °C");
  });

  test("uses crit then max as the bar ceiling and never invents an absent ceiling", () => {
    expect(rules.sensorBarPercent(54, undefined, undefined)).toBeNull();
    expect(rules.sensorBarPercent(54, 105, undefined)).toBeCloseTo(51.428571, 5);
    expect(rules.sensorBarPercent(54, 91, 105)).toBeCloseTo(51.428571, 5);
    expect(rules.sensorBarPercent(110, 91, 105)).toBe(100);
    expect(rules.sensorBarPercent(-2, 91, 105)).toBe(0);
  });

  test("derives critical, warning, and normal severity only from present thresholds", () => {
    expect(rules.sensorSeverity(54, undefined, undefined)).toBe("normal");
    expect(rules.sensorSeverity(106, 105, 105)).toBe("critical");
    expect(rules.sensorSeverity(95, 91, 105)).toBe("warn");
    expect(rules.sensorSeverity(90, 91, 105)).toBe("normal");
  });

  test("ignores thresholds above 200 degrees while preserving usable thresholds", () => {
    expect(rules.sensorBarPercent(54, 65261850, undefined)).toBeNull();
    expect(rules.sensorSeverity(65261850, 65261850, undefined)).toBe("normal");
    expect(rules.sensorBarPercent(47.5, 95, undefined)).toBe(50);
    expect(rules.sensorSeverity(95, 95, undefined)).toBe("warn");
  });

  test("returns no chip groups for a missing or empty sensor list", () => {
    expect(rules.groupSensorsByChip(undefined)).toEqual([]);
    expect(rules.groupSensorsByChip([])).toEqual([]);
  });

  test("groups sheep's five coretemp readings in their original order", () => {
    expect(rules.groupSensorsByChip(sheepSensors)).toEqual([
      { chip: "coretemp", readings: sheepSensors },
    ]);
  });

  test("groups missing and empty chip names together under unknown", () => {
    const readings = [
      { kind: "temp", label: "Package", value: 54 },
      { chip: "", kind: "temp", label: "Core 0", value: 51 },
    ];
    const groups = rules.groupSensorsByChip(readings);

    expect(groups).toEqual([{ chip: "unknown", readings }]);
    expect(groups.some(({ chip }) => chip === "undefined")).toBe(false);
  });

  test("classifies thermal card tiers from hardware thresholds first, then absolute Celsius", () => {
    expect(rules.sensorThermalTier(42, undefined, undefined)).toBe("cool");
    expect(rules.sensorThermalTier(55, undefined, undefined)).toBe("warm");
    expect(rules.sensorThermalTier(74, undefined, undefined)).toBe("hot");
    expect(rules.sensorThermalTier(88, undefined, undefined)).toBe("critical");
    expect(rules.sensorThermalTier(62, 60, 80)).toBe("hot");
    expect(rules.sensorThermalTier(81, 60, 80)).toBe("critical");
    expect(rules.sensorThermalTier(Number.NaN, undefined, undefined)).toBe("unknown");
    expect(rules.sensorThermalTierLabel("cool")).toBe("COOL");
    expect(rules.sensorThermalTierLabel("warm")).toBe("WARM");
    expect(rules.sensorThermalTierLabel("hot")).toBe("HOT");
    expect(rules.sensorThermalTierLabel("critical")).toBe("CRIT");
  });

  test("falls back to a 0-100C bar scale for threshold-free sensors while keeping hardware ceilings", () => {
    expect(rules.sensorCardBarPercent(54, undefined, undefined)).toBe(54);
    expect(rules.sensorCardBarPercent(118, undefined, undefined)).toBe(100);
    expect(rules.sensorCardBarPercent(54, 105, undefined)).toBeCloseTo(51.428571, 5);
    expect(rules.sensorCardBarPercent(Number.NaN, undefined, undefined)).toBeNull();
  });

  test("groups generic macOS Apple Silicon sensors into subsystems sorted by least headroom first", () => {
    const macSensors = [
      { chip: "macos", kind: "temp", label: "Battery 1", value: 47.0 },
      { chip: "macos", kind: "temp", label: "PMU tdie3", value: 86.4 },
      { chip: "macos", kind: "temp", label: "GPU MTR Temp Sensor0", value: 76.1 },
      { chip: "macos", kind: "temp", label: "SOC MTR Temp Sensor1", value: 64.0 },
      { chip: "macos", kind: "temp", label: "NAND CH0 temp", value: 68.5 },
      { chip: "macos", kind: "temp", label: "Airport", value: 39.0 },
    ];
    const grouped = rules.groupSensorsForDisplay(macSensors);
    // Battery (55-47=8° left), CPU (95-86.4=8.6° left), NAND (80-68.5=11.5° left), GPU (88-76.1=11.9° left)
    expect(grouped.map((g) => g.name)).toEqual([
      "Battery",
      "CPU / PMU",
      "Storage / NAND",
      "GPU",
      "SoC / Die",
      "System / Board",
    ]);
    expect(grouped[0]?.tier).toBe("hot");
    expect(grouped[1]?.tier).toBe("hot");
    expect(grouped[2]?.tier).toBe("warm");
  });

  test("computes per-subsystem headroom limits and velocity rate cleanly", () => {
    const nand = { chip: "macos", kind: "temp", label: "NAND CH0 temp", value: 68.0 };
    const cpu = { chip: "macos", kind: "temp", label: "PMU tdie1", value: 68.0 };
    expect(rules.sensorHeadroomTier(nand)).toBe("warm");
    expect(rules.sensorHeadroomTier(cpu)).toBe("cool");
    expect(rules.sensorHeadroomC(nand)).toBe(12);
    expect(rules.sensorHeadroomC(cpu)).toBe(27);
    expect(rules.sensorRatePerMin([{ atMs: 0, value: 60 }, { atMs: 30_000, value: 62 }])).toBeCloseTo(4, 5);
  });

  test("parses comma and newline separated chip names without hiding duplicates", () => {
    expect(rules.parseThermalExtraChips("coretemp, k10temp\napplesmc\ncoretemp")).toEqual([
      "coretemp",
      "k10temp",
      "applesmc",
      "coretemp",
    ]);
    expect(rules.formatThermalExtraChips(["coretemp", "k10temp"])).toBe("coretemp\nk10temp");
  });
});

describe("dashboard thermal settings rules", () => {
  test.each(["amdgpu", "i915"])("rejects reserved non-CPU chip %s inline", (chip) => {
    expect(rules.validateThermalSettings({ enabled: true, extraChips: [chip] })).toEqual([
      "thermal.extraChips must not name a chip already reported elsewhere: amdgpu, i915",
    ]);
  });

  test("points NVMe users to the separate opt-in and validates fan chip names", () => {
    expect(rules.validateThermalSettings({ extraChips: ["nvme"] })).toEqual([
      "Use driveTemps.nvme instead of thermal.extraChips for nvme",
    ]);
    expect(rules.validateFanSettings({ enabled: false, chips: [] })).toEqual([]);
    expect(rules.validateFanSettings({ enabled: true, chips: ["amdgpu", "nct6775"] })).toEqual([]);
    for (const chips of [[], ["nct", "nct"], ["../hwmon"], Array.from({length: 17}, (_, i) => "c" + i)]) {
      expect(rules.validateFanSettings({ enabled: true, chips })).toHaveLength(1);
    }
    const settings = { thermal: { enabled: false, extraChips: [] }, driveTemps: { nvme: true, sata: false },
      fans: { enabled: true, chips: ["nct6775"] } };
    expect(rules.settingsPutPayload(settings, false, false, true)).toEqual(settings);
    expect(rules.settingsPutPayload(settings, false, false, false)).toEqual({});
  });

  test("still accepts an ordinary explicitly configured CPU chip", () => {
    expect(rules.validateThermalSettings({ enabled: true, extraChips: ["cpu_thermal"] })).toEqual([]);
  });

  test("rejects a thermal chip name with a bad character", () => {
    expect(rules.validateThermalSettings({ enabled: true, extraChips: ["CoreTemp"] })).toEqual([
      "thermal.extraChips entries must match ^[a-z0-9_]{1,32}$",
    ]);
  });

  test("rejects a seventeenth thermal chip name", () => {
    const extraChips = Array.from({ length: 17 }, (_, index) => `chip_${index}`);
    expect(rules.validateThermalSettings({ enabled: true, extraChips })).toEqual([
      "thermal.extraChips accepts at most 16 chip names",
    ]);
  });

  test("rejects duplicate thermal chip names", () => {
    expect(rules.validateThermalSettings({ enabled: true, extraChips: ["coretemp", "coretemp"] })).toEqual([
      'thermal.extraChips contains duplicate chip name "coretemp"',
    ]);
  });

  test("reports the first per-chip failure in backend order", () => {
    expect(rules.validateThermalSettings({
      enabled: true,
      extraChips: ["cpu_a", "cpu_a", "amdgpu"],
    })).toEqual([
      'thermal.extraChips contains duplicate chip name "cpu_a"',
    ]);
  });

  test("omits unsupported thermal settings and sends only the supported block fields", () => {
    const settings = {
      defaultHistoryWindow: "live",
      thermal: { enabled: true, extraChips: ["applesmc"], ignored: "not-on-wire" },
    };
    expect(rules.settingsPutPayload(settings, false, false, false)).toEqual({
      defaultHistoryWindow: "live",
    });
    expect(rules.settingsPutPayload(settings, false, false, true)).toEqual({
      defaultHistoryWindow: "live",
      thermal: { enabled: true, extraChips: ["applesmc"] },
    });
  });

  test("keeps the existing two-argument ladder payload byte-identical", () => {
    const settings = {
      defaultHistoryWindow: "90d",
      retentionLadder: { l1: { keepDays: 3 }, l2: { keepDays: 30 } },
      otel: { enabled: false },
    };
    expect(JSON.stringify(rules.settingsPutPayload(settings, true))).toBe(JSON.stringify(settings));
  });

  test("keeps the existing three-argument OTel payload byte-identical", () => {
    const settings = {
      defaultHistoryWindow: "live",
      retentionLadder: { l1: { keepDays: 3 } },
      otel: { enabled: true },
    };
    expect(JSON.stringify(rules.settingsPutPayload(settings, false, false))).toBe(
      JSON.stringify({ defaultHistoryWindow: "live" }),
    );
  });
});

describe("dashboard thermal DOM contracts", () => {
  const html = readFileSync("agent/assets/dashboard/index.html", "utf8");
  const app = readFileSync("agent/assets/dashboard/app.js", "utf8");
  const styles = readFileSync("agent/assets/dashboard/styles.css", "utf8");

  test("relocates the thermal panel below gauges, live history, metric band, and GPU", () => {
    expect(html.indexOf('id="overview"')).toBeLessThan(html.indexOf('id="history"'));
    expect(html.indexOf('id="history"')).toBeLessThan(html.indexOf('class="metric-band"'));
    expect(html.indexOf('class="metric-band"')).toBeLessThan(html.indexOf('id="gpu-panel"'));
    expect(html.indexOf('id="gpu-panel"')).toBeLessThan(html.indexOf('id="thermal-panel"'));
    expect(html.indexOf('id="thermal-panel"')).toBeLessThan(html.indexOf('id="filesystem"'));
    expect(html).toContain('class="panel thermal-panel" id="thermal-panel" data-section="overview" aria-label="Thermals" hidden');
    expect(html).toContain('id="thermal-collapse-button"');
    expect(html).toContain('data-thermal-mode="cards"');
    expect(html).toContain('data-thermal-mode="grouped"');
    expect(html).toContain('data-thermal-mode="trends"');
    expect(html).toContain('data-thermal-mode="arcs"');
    expect(html).toContain('data-thermal-mode="leds"');
    expect(html).toContain('data-thermal-sort="headroom"');
    expect(html).toContain('data-thermal-sort="temp"');
    expect(html).toContain('data-theme-option="thermal"');
    expect(html).toContain('id="thermal-expand-button"');
    expect(html).toContain('id="thermal-settings-group" hidden');
    expect(html).toContain('id="daemon-thermal-enabled"');
    expect(html).toContain('id="daemon-thermal-extra-chips"');
    expect(html).toContain('id="thermal-status"');
    expect(app).toContain(
      "renderThermals(displaySensors(snapshot), { record: snapshot.timestamp === state.lastSnapshot?.timestamp })",
    );
    expect(app).toContain("renderThermalCoverage(coverage?.thermal)");
    expect(styles).toContain(".thermal-panel");
    expect(styles).toContain(".thermal-cards");
    expect(styles).toContain(".thermal-card--cool");
    expect(styles).toContain(".thermal-card--warm");
    expect(styles).toContain(".thermal-card--hot");
    expect(styles).toContain(".thermal-card--critical");
    expect(styles).toContain("var(--amber)");
    expect(styles).toContain("var(--red)");
  });

  test("keeps the thermal settings group hidden without server capability", () => {
    const group = new FakeElement("fieldset");
    const elements = {
      historyLadderSettingsGroup: new FakeElement(),
      historyLadderUnavailable: new FakeElement(),
      exportSettingsButton: new FakeElement(),
      importSettingsButton: new FakeElement(),
      daemonRetentionHours: new FakeElement(),
      daemonRollupRetentionDays: new FakeElement(),
      daemonRetentionHoursDerived: new FakeElement(),
      daemonRollupRetentionDaysDerived: new FakeElement(),
      otelSettingsGroup: new FakeElement(),
      thermalSettingsGroup: group,
      advancedDocumentSettingsGroup: new FakeElement(),
      advancedSettingsUnavailable: new FakeElement(),
      advancedOtelSubTab: new FakeElement(),
      advancedDocumentSubTab: new FakeElement(),
    };
    const state = {
      retentionLadderAvailable: false,
      otelAvailable: false,
      thermalAvailable: rules.thermalCapabilityFrom({ defaultHistoryWindow: "live" }),
      historyCoverage: null,
    };
    const sync = new Function(
      "elements",
      "state",
      "setHidden",
      "renderTierCoverage",
      "syncSettingsTabAvailability",
      `${extractFunction(app, "syncRetentionLadderAvailability")}; return syncRetentionLadderAvailability;`,
    )(
      elements,
      state,
      // Null-guarded exactly like the real setHidden(). A stub that is stricter
      // than the function it stands in for reports failures the product does
      // not have -- this one did, the first time an optional element was added.
      (node: FakeElement | undefined, hidden: boolean) => { if (node) node.hidden = hidden; },
      () => {},
      () => {},
    ) as () => void;
    sync();
    expect(group.hidden).toBe(true);
    // With neither Advanced capability present, both of its sub-tabs go too.
    expect(elements.advancedOtelSubTab.hidden).toBe(true);
    expect(elements.advancedDocumentSubTab.hidden).toBe(true);
  });

  test("hides the thermal panel for absent and empty sensors and renders headroom-aware color cards", () => {
    const { render, panel, summary, count, groups, expandWrap } = thermalRenderer();
    render(undefined);
    expect(panel.hidden).toBe(true);
    render([]);
    expect(panel.hidden).toBe(true);
    render(sheepSensors);
    expect(panel.hidden).toBe(false);
    expect(count.textContent).toBe("5 sensors");
    expect(summary.textContent).toBe("Least headroom: Package id 0 54.0 °C (51° left) · Avg 52.0 °C");
    const cards = withClass(groups, "thermal-card");
    expect(cards).toHaveLength(5);
    expect(cards[0]?.dataset.tier).toBe("cool");
    expect(withClass(groups, "thermal-threshold")[0]?.textContent).toBe("max 105 °C · crit 105 °C");
    expect(withClass(groups, "thermal-bar")).toHaveLength(5);
    expect(withClass(groups, "thermal-bar-tick--warn")).toHaveLength(5);
    expect(withClass(groups, "thermal-bar-tick--crit")).toHaveLength(5);
    expect(expandWrap.hidden).toBe(true);
  });

  test("pairs cooling cards by adapter on a dual GPU machine", () => {
    const { render, fanCards } = thermalRenderer();
    render([0, 1].flatMap((gpu) => ["fan", "pwm"].map((kind) => ({
      stableId: `hwmon-amdgpu-${gpu}-${kind}1`, chip: "amdgpu", kind, value: 100,
    }))));
    const tags = withClass(fanCards, "thermal-chip-tag").map((node) => node.textContent);
    expect(tags.sort()).toEqual(["amdgpu #1 · Fan speed", "amdgpu #1 · PWM duty",
      "amdgpu #2 · Fan speed", "amdgpu #2 · PWM duty"]);
  });

  test("keeps fan and PWM values out of temperature summaries, headroom, bars and session peaks", () => {
    const { render, fanCards, groups, panel, summary, state } = thermalRenderer();
    const fans = [
      { kind: "fan", chip: "board", label: "Fan", value: 1200 },
      { kind: "fan", chip: "board", label: "Idle", value: 0 },
      { kind: "pwm", chip: "board", label: "Duty", value: 128 },
      { kind: "pwm", chip: "board", label: "Full", value: 255 },
      { kind: "pwm", chip: "board", label: "Off", value: 0 },
    ];
    const all = [...fans, ...sheepSensors, { kind: "power", value: 999 }];
    expect(rules.summarizeSensors(all)).toEqual(rules.summarizeSensors(sheepSensors));
    expect(rules.groupSensorsByChip(all)).toEqual(rules.groupSensorsByChip(sheepSensors));
    expect(rules.sortSensorsByTemperature(all)).toEqual(rules.sortSensorsByTemperature(sheepSensors));
    for (const mode of ["cards", "grouped", "leds", "arcs", "trends"]) {
      state.thermalViewMode = mode;
      render(all);
      expect(withClass(fanCards, "fan-value").map((node) => node.textContent)).toEqual([
        "1200 RPM", "0 RPM", "50%", "100%", "0%",
      ]);
      expect(state.thermalSessionMax.size).toBe(5);
      expect(summary.textContent).toContain("Avg 52.0 °C");
    }
    render(fans);
    expect(panel.hidden).toBe(false);
    expect(groups.children).toHaveLength(0);
    render([]);
    expect(panel.hidden).toBe(true);
    expect(fanCards.children).toHaveLength(0);
  });

  test("deduplicates drive snapshots and plots each slow sample once", () => {
    const sensor = { stableId: "drive-nvme-0000_01_00_0-temp1", kind: "temp", chip: "nvme", value: 70 };
    const driveSample = { capturedAtMs: 1000, sensors: [sensor] };
    const list = rules.displaySensors({ sensors: [sensor], driveSample });
    expect(list).toEqual(rules.displaySensors({ sensors: [], driveSample }));
    expect(list).toHaveLength(1);
    expect(rules.groupSensorsForDisplay(list)[0].name).toBe("Drives");
    const { render, state } = thermalRenderer();
    render(list, { nowMs: 2000 });
    render(list, { nowMs: 3000 });
    expect(state.thermalHistory.get(sensor.stableId)).toEqual([{ atMs: 1000, value: 70 }]);
  });

  test("supports all five thermal views (Cards, Grouped + Core Strip, Trends, Arcs, LEDs), Show all, and Collapse", () => {
    const manySensors = Array.from({ length: 20 }, (_, i) => ({
      chip: "macos",
      kind: "temp",
      label: i === 0 ? "GPU MTR Temp Sensor0" : `PMU tdie${i}`,
      value: 35 + i * 2.8,
    }));

    const { render, body, groups, expandWrap, expandButton, collapseButton, state } = thermalRenderer();
    render(manySensors, { nowMs: 1_000 });
    render(manySensors, { nowMs: 10_000 });
    expect(withClass(groups, "thermal-card")).toHaveLength(12);
    expect(withClass(groups, "thermal-mini-spark")).toHaveLength(12);
    expect(expandWrap.hidden).toBe(false);
    expect(expandButton.textContent).toBe("Show all 20 sensors (8 more)");

    state.thermalShowAll = true;
    render(manySensors, { record: false });
    expect(withClass(groups, "thermal-card")).toHaveLength(20);
    expect(expandButton.textContent).toBe("Show top 12");

    state.thermalShowAll = false;
    state.thermalViewMode = "grouped";
    render(manySensors, { record: false });
    expect(withClass(groups, "thermal-group").length).toBe(2);
    expect(withClass(groups, "thermal-core-cell").length).toBe(19);
    expect(expandWrap.hidden).toBe(true);

    state.thermalViewMode = "trends";
    render(manySensors, { record: false });
    expect(withClass(groups, "thermal-trend-row")).toHaveLength(12);
    expect(expandWrap.hidden).toBe(false);

    state.thermalViewMode = "arcs";
    render(manySensors, { record: false });
    expect(withClass(groups, "thermal-arc-card")).toHaveLength(12);

    state.thermalViewMode = "leds";
    render(manySensors, { record: false });
    expect(withClass(groups, "thermal-led-row")).toHaveLength(12);
    expect(withClass(groups, "thermal-led-col")).toHaveLength(19);

    state.thermalCollapsed = true;
    render(manySensors, { record: false });
    expect(body.hidden).toBe(true);
    expect(collapseButton.textContent).toBe("Expand");
    expect(collapseButton.attributes.get("aria-expanded")).toBe("false");
  });

  test("renders a threshold-free macOS card with per-subsystem headroom tier, bar ticks, and headroom text", () => {
    const { render, groups } = thermalRenderer();
    render([{ chip: "macos", kind: "temp", label: "NAND CH0 temp", value: 74 }]);
    const cards = withClass(groups, "thermal-card");
    expect(cards).toHaveLength(1);
    expect(cards[0]?.dataset.tier).toBe("hot");
    expect(cards[0]?.attributes.get("aria-label")).toBe("macos NAND CH0 temp: 74.0 °C; state normal");
    expect(withClass(cards[0]!, "thermal-tier-badge")[0]?.textContent).toBe("HOT");
    expect(withClass(cards[0]!, "thermal-threshold")[0]?.textContent).toBe("6° left");
    expect(withClass(cards[0]!, "thermal-bar")).toHaveLength(1);
  });

  test("shows thermal coverage only when enabled and never includes a sensor value", () => {
    const status = new FakeElement("div");
    const render = new Function(
      "elements",
      "setHidden",
      "formatCount",
      "formatCoverageTime",
      `${extractFunction(app, "renderThermalCoverage")}; return renderThermalCoverage;`,
    )(
      { historyThermalStatus: status },
      (node: FakeElement, hidden: boolean) => { node.hidden = hidden; },
      rules.formatCount,
      (value: number | undefined) => value === undefined ? "-" : `time-${value}`,
    ) as (thermal?: Record<string, unknown>) => void;

    render(undefined);
    expect(status.hidden).toBe(true);
    render({ enabled: false, sensorCount: 5 });
    expect(status.hidden).toBe(true);
    render({ enabled: true, sensorCount: 5, oldestCapturedAtMs: 100, newestCapturedAtMs: 200 });
    expect(status.hidden).toBe(false);
    expect(status.textContent).toBe("Thermals — 5 sensors · time-100 → time-200");
    expect(status.textContent).not.toContain("54");
  });

  test("labels are classified by the table that the webhook alerts use", () => {
    // The Rust side runs the same table in alert_readings.rs.
    const table = JSON.parse(readFileSync("agent/crates/tinytop-agent/tests/fixtures/sensor-labels.json", "utf8"));
    expect(table.length > 0).toBe(true);
    for (const { chip, label, part, critical } of table) {
      const sensor = { chip, label, kind: "temp", value: 40 };
      expect(`${chip}/${label}: ${rules.classifySensorSubsystem(sensor)}`).toBe(`${chip}/${label}: ${part}`);
      expect(rules.sensorEffectiveLimits(sensor).crit).toBe(critical);
    }
  });
});
