// Settings › Performance: what this computer is and how much of it Almend is using. Measured
// only while this tab is open (a reading every two seconds) and never sent anywhere.
import { useCallback, useEffect, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import type { PerformanceBattery, PerformanceDisk, PerformanceMachine, PerformanceSample } from "../ipc/types";
import { Badge, Button, InlineMessage, Skeleton } from "./primitives";

/** How often Almend is measured while the tab is open. */
export const SAMPLE_EVERY_MS = 2000;
/** Readings kept for the small charts (one minute). */
const HISTORY = 30;

const GIB = 2 ** 30;

// Memory is counted in binary units (GiB, MiB), disk in decimal (GB, MB), and each says which.
function gib(bytes: number): { n: string; unit: string } {
  return bytes >= GIB
    ? { n: (bytes / GIB).toFixed(1), unit: "GiB" }
    : { n: String(Math.round(bytes / 2 ** 20)), unit: "MiB" };
}

function gibWhole(bytes: number): string {
  return `${Math.round(bytes / GIB)} GiB`;
}

function diskBytes(b: number): string {
  if (b >= 1e9) return `${(b / 1e9).toFixed(1)} GB`;
  if (b >= 1e6) return `${Math.round(b / 1e6)} MB`;
  return `${Math.max(1, Math.round(b / 1e3))} KB`;
}

export function powerText(b: PerformanceBattery): string {
  switch (b.state) {
    case "on_battery":
      return `On battery, ${b.percent}%`;
    case "charging":
      return `Charging, ${b.percent}%`;
    case "full":
      return "Plugged in, full";
    case "plugged_in":
      return `Plugged in, ${b.percent}%`;
    default:
      return `${b.percent}%`;
  }
}

/** A small line chart of the last readings; the number beside it says the same thing. */
function Spark({ values, max }: { values: number[]; max: number }) {
  if (values.length < 2) return <div className="perf-spark" aria-hidden="true" />;
  const w = 100;
  const h = 24;
  const step = w / (HISTORY - 1);
  const x0 = w - (values.length - 1) * step;
  const points = values.map((v, i) => `${(x0 + i * step).toFixed(1)},${(h - (Math.min(v, max) / max) * h).toFixed(1)}`);
  return (
    <svg className="perf-spark" viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="none" aria-hidden="true">
      <polygon className="fill" points={`${x0.toFixed(1)},${h} ${points.join(" ")} ${w},${h}`} />
      <polyline className="line" points={points.join(" ")} />
    </svg>
  );
}

function Fact({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div>
      <dt>{label}</dt>
      <dd>{children}</dd>
    </div>
  );
}

export function PerformancePage({ api }: { api: Api }) {
  const [machine, setMachine] = useState<PerformanceMachine | null>(null);
  const [disk, setDisk] = useState<PerformanceDisk | null>(null);
  const [sample, setSample] = useState<PerformanceSample | null>(null);
  const [cpu, setCpu] = useState<number[]>([]);
  const [mem, setMem] = useState<number[]>([]);
  const [failed, setFailed] = useState(false);
  const [machineFailed, setMachineFailed] = useState(false);
  const [diskFailed, setDiskFailed] = useState(false);
  const inFlight = useRef(false);
  const alive = useRef(true);

  const readSample = useCallback(async () => {
    // One reading at a time: a slow one isn't piled on, and two close together read a false CPU.
    if (inFlight.current) return;
    inFlight.current = true;
    try {
      const s = await api.performanceSample();
      if (!alive.current) return;
      setFailed(false);
      setSample(s);
      if (s.cpu_percent !== null) setCpu((h) => [...h, s.cpu_percent as number].slice(-HISTORY));
      setMem((h) => [...h, s.memory_bytes].slice(-HISTORY));
    } catch {
      if (alive.current) {
        // Old numbers aren't kept on screen as if they were current.
        setFailed(true);
        setSample(null);
        setCpu([]);
        setMem([]);
      }
    } finally {
      inFlight.current = false;
    }
  }, [api]);

  const loadStatic = useCallback(async () => {
    setMachineFailed(false);
    setDiskFailed(false);
    api.performanceMachine().then(
      (m) => alive.current && setMachine(m),
      () => alive.current && setMachineFailed(true),
    );
    api.performanceDisk().then(
      (d) => alive.current && setDisk(d),
      () => alive.current && setDiskFailed(true),
    );
  }, [api]);

  useEffect(() => {
    alive.current = true;
    void loadStatic();
    void readSample();
    // Only while the tab is open and showing: a hidden window isn't measured.
    const id = window.setInterval(() => {
      if (document.visibilityState !== "hidden") void readSample();
    }, SAMPLE_EVERY_MS);
    return () => {
      alive.current = false;
      window.clearInterval(id);
      void api.performanceStop().catch(() => undefined);
    };
  }, [api, loadStatic, readSample]);

  const cores = machine?.cores_logical ?? null;
  const memPct = sample === null || sample.total_memory_bytes === 0 ? null : (sample.memory_bytes / sample.total_memory_bytes) * 100;

  return (
    <>
      <p className="dn-help perf-intro">
        How much of this computer Almend is using. It is measured only while this tab is open, every 2 seconds, and never leaves
        this computer. The processor and memory figures are for the Almend app itself; programs it starts, such as the dictation
        helper, tool servers, add-ons and other model servers, aren't counted. Memory is what the app holds in RAM; on Apple
        silicon the graphics memory a model uses isn't included.
      </p>

      {(failed || machineFailed || diskFailed) && (
        <InlineMessage
          tone="error"
          action={
            <Button
              variant="secondary"
              onClick={() => {
                setFailed(false);
                void loadStatic();
                void readSample();
              }}
            >
              Try again
            </Button>
          }
        >
          {failed ? "Couldn't read this computer's numbers." : machineFailed ? "Couldn't read what this computer is." : "Couldn't measure Almend's folder."}
        </InlineMessage>
      )}

      <section className="card" aria-labelledby="perf-machine-h">
        <div className="perf-head">
          <h2 id="perf-machine-h">This computer</h2>
          {sample !== null && !failed && <Badge tone="success">Live · every 2 seconds</Badge>}
        </div>
        {machine === null && machineFailed ? null : machine === null ? (
          <>
            <Skeleton width="60%" />
            <Skeleton width="40%" />
          </>
        ) : (
          <dl className="perf-facts">
            <Fact label="Chip">{machine.chip === "" ? "Not reported" : machine.chip}</Fact>
            <Fact label="Processor cores">
              {machine.cores_physical !== null && machine.cores_physical !== machine.cores_logical
                ? `${machine.cores_physical} (${machine.cores_logical} threads)`
                : String(machine.cores_logical)}
            </Fact>
            <Fact label="Memory">
              {gibWhole(machine.memory_bytes)}
              {machine.unified_memory ? ", shared with the graphics" : ""}
            </Fact>
            <Fact label="Free disk">{machine.disk_free_bytes === null ? "Not reported" : diskBytes(machine.disk_free_bytes)}</Fact>
            <Fact label="System">{machine.system === "" ? "Not reported" : machine.system}</Fact>
          </dl>
        )}
      </section>

      <ul className="perf-tiles" aria-label="Almend's use of this computer">
        <li className="perf-tile">
          <span className="perf-label">Processor</span>
          <span className="perf-value">
            {sample?.cpu_percent == null ? "—" : Math.round(sample.cpu_percent)}
            <small>{sample?.cpu_percent == null ? "" : " %"}</small>
          </span>
          <span className="dn-help">
            Almend (this app), including its models{cores !== null ? `, of ${cores} cores` : ""}
          </span>
          <Spark values={cpu} max={100} />
        </li>
        <li className="perf-tile">
          <span className="perf-label">Memory</span>
          <span className="perf-value">
            {sample === null ? "—" : gib(sample.memory_bytes).n}
            <small>{sample === null ? "" : ` ${gib(sample.memory_bytes).unit}`}</small>
          </span>
          <span className="dn-help">
            {sample === null || memPct === null
              ? "Held by Almend (this app)"
              : `Held by Almend (this app), of ${gibWhole(sample.total_memory_bytes)} · ${memPct < 1 ? "under 1" : Math.round(memPct)}% of this computer`}
          </span>
          <Spark values={mem} max={Math.max(sample?.total_memory_bytes ?? 1, 1)} />
        </li>
      </ul>

      <section className="card" aria-labelledby="perf-disk-h">
        <h2 id="perf-disk-h">Disk used by Almend</h2>
        {diskFailed ? (
          <p className="dn-help">Not measured.</p>
        ) : disk === null ? (
          <Skeleton kind="block" />
        ) : (
          <>
            <p className="dn-help">
              {disk.partial ? "At least " : ""}
              {diskBytes(disk.models_bytes + disk.data_bytes)} in Almend's folder on this computer.
              {disk.partial ? " Some folders couldn't be read, so this may be more." : ""}
            </p>
            <div
              className="perf-bar"
              role="img"
              aria-label={`Models ${diskBytes(disk.models_bytes)}, everything else ${diskBytes(disk.data_bytes)}`}
            >
              <i className="models" style={{ flexGrow: disk.models_bytes }} />
              <i className="data" style={{ flexGrow: disk.data_bytes }} />
            </div>
            <ul className="perf-rows">
              <li>
                <span>
                  <b>Models</b>
                  <span className="dn-help">Downloaded models and their partial downloads.</span>
                </span>
                <span>{diskBytes(disk.models_bytes)}</span>
              </li>
              <li>
                <span>
                  <b>Chats, projects, files and the rest</b>
                  <span className="dn-help">
                    Your conversations, project files, artifacts, memory and the search index.
                  </span>
                </span>
                <span>{diskBytes(disk.data_bytes)}</span>
              </li>
            </ul>
          </>
        )}
      </section>

      {(sample?.battery != null || sample?.battery_unreadable === true) && (
        <section className="card" aria-labelledby="perf-power-h">
          <h2 id="perf-power-h">Battery</h2>
          {sample.battery !== null ? (
            <ul className="perf-rows">
              <li>
                <span>Power</span>
                <span>{powerText(sample.battery)}</span>
              </li>
            </ul>
          ) : (
            <p className="dn-help">Couldn't read the battery.</p>
          )}
        </section>
      )}
    </>
  );
}
