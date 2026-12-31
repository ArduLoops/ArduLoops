// What one filter of the rate loop does: its magnitude response (what passes, what is cut) and a
// sample signal before and after, with the delay it adds to a stick move. Computed from the live
// parameters with the firmware's own filter formulas (src/lib/filters.ts).
import "./FilterView.css";
import { centres, DELAY_HZ, delayMs, gainDb, sampleSignal, type FilterSpec } from "../lib/filters";
import { useT } from "../i18n/i18n";
import { useVehicle } from "../mav/view";

const W = 560;
const H = 150;
const BODE = { x: 34, y: 14, w: 230, h: 104 };
const TIME = { x: 300, y: 14, w: 250, h: 104 };
const F_MAX = 300;
const DB_MIN = -40;

// Linear, as in ArduPilot's Filter Review: on a log axis 1–30 Hz, where a gyro filter does nothing,
// took more than half of the plot, and the notches were squeezed at its right edge.
const fx = (f: number) => BODE.x + (f / F_MAX) * BODE.w;
const dy = (db: number) => BODE.y + (Math.max(DB_MIN, Math.min(0, db)) / DB_MIN) * BODE.h;

/** Where the cut starts: the cutoff of a low-pass, the centre of a notch. */
function marker(f: FilterSpec): number | null {
  return f.hz > 0 ? f.hz : null;
}

export function FilterView({ spec, title, accent }: { spec: FilterSpec; title: string; accent: string }) {
  const t = useT();
  const rover = useVehicle() === "rover";
  // NaN: the value is not read yet (no link). 0: the filter is off.
  const unknown = Number.isNaN(spec.hz);
  const off = unknown || !(spec.hz > 0) || (spec.kind === "notch" && spec.harmonics === 0);
  // Magnitude curve. A notch dip is narrower than the grid step, so each centre is
  // added as its own point: otherwise the drawn dip is shallower than the real one.
  const fr: number[] = [];
  for (let i = 0; i <= 240; i++) fr.push((F_MAX * i) / 240);
  if (!off) fr.push(...centres(spec).filter((c) => c <= F_MAX));
  const pts = fr
    .filter((f) => f < spec.fs / 2)
    .sort((a, b) => a - b)
    .map((f) => `${fx(f).toFixed(1)},${dy(off ? 0 : gainDb(spec, f)).toFixed(1)}`);
  const curve = `M ${pts.join(" L ")}`;
  const area = `${curve} L ${pts[pts.length - 1].split(",")[0]},${BODE.y + BODE.h} L ${BODE.x},${BODE.y + BODE.h} Z`;
  const m = marker(spec);

  // Sample signal before and after.
  const sig = sampleSignal(spec, 0.6);
  const out = off ? sig.noisy : sig.out;
  const track = spec.kind === "notch" && !off ? spec.track : undefined;
  const n = sig.t.length;
  const tx = (i: number) => TIME.x + (i / (n - 1)) * TIME.w;
  const ty = (v: number) => TIME.y + TIME.h / 2 - (v / 1.9) * (TIME.h / 2);
  const line = (a: number[]) => a.map((v, i) => `${i ? "L" : "M"} ${tx(i).toFixed(1)} ${ty(v).toFixed(1)}`).join(" ");

  const delay = off ? 0 : delayMs(spec);
  const cutAt = spec.kind === "notch" ? spec.hz : 80;
  const cutDb = off ? 0 : gainDb(spec, cutAt);
  const ms = delay < 1 ? delay.toFixed(1) : Math.round(delay).toString();
  const hiX = track ? fx(Math.min(F_MAX, track.hi ?? F_MAX)) : 0;

  return (
    <div className="fview" style={{ ["--fv" as string]: accent }}>
      <div className="fview-head">
        <b>{title}</b>
        {unknown ? (
          <span className="off">{t("No value yet: link a vehicle.")}</span>
        ) : off ? (
          <span className="off">{t("off — passes everything, no delay")}</span>
        ) : (
          <>
            <span>
              {t("{db} dB at {hz} Hz", { db: cutDb.toFixed(0), hz: Math.round(cutAt) })}
            </span>
            <span className={delay >= 10 ? "lag hot" : "lag"}>{t("delay at {hz} Hz ≈ {ms} ms", { hz: DELAY_HZ, ms })}</span>
            {track ? (
              <span className="travel-t">
                {track.hi
                  ? t("centre {lo}–{hi} Hz with throttle", { lo: Math.round(track.lo), hi: Math.round(track.hi) })
                  : t("centre follows {src}, ≥ {lo} Hz", { src: track.src, lo: Math.round(track.lo) })}
              </span>
            ) : null}
          </>
        )}
      </div>
      <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={t("Filter response and a sample signal")}>
        {track ? (
          // Where the centre travels in flight: from FREQ·FM_RAT up to full throttle (throttle mode),
          // or open-ended when it follows RPM, ESC telemetry or the FFT.
          <g>
            <rect x={fx(track.lo)} y={BODE.y} width={Math.max(2, hiX - fx(track.lo))} height={BODE.h} className={track.hi ? "travel" : "travel open"} />
          </g>
        ) : null}
        {[0, -20, -40].map((db) => (
          <g key={db}>
            <line x1={BODE.x} x2={BODE.x + BODE.w} y1={dy(db)} y2={dy(db)} className="grid" />
            <text x={BODE.x - 5} y={dy(db) + 3} className="tick" textAnchor="end">
              {db}
            </text>
          </g>
        ))}
        {[0, 100, 200].map((f) => (
          <text key={f} x={fx(f)} y={BODE.y + BODE.h + 13} className="tick" textAnchor="middle">
            {f}
          </text>
        ))}
        <text x={BODE.x + BODE.w} y={BODE.y + BODE.h + 13} className="tick" textAnchor="end">
          Hz
        </text>
        <path d={area} className="area" />
        <path d={curve} className="curve" />
        {m && !off ? (
          <g>
            <line x1={fx(m)} x2={fx(m)} y1={BODE.y} y2={BODE.y + BODE.h} className="mark" />
            <text x={fx(m) - 3} y={BODE.y - 4} className="mark-t">
              {track?.src === "throttle" ? t(rover ? "{hz} Hz at the reference throttle" : "{hz} Hz at hover", { hz: Math.round(m) }) : `${Math.round(m)} Hz`}
            </text>
          </g>
        ) : null}

        <text x={TIME.x} y={BODE.y + BODE.h + 13} className="tick">
          {t("in")}
        </text>
        <text x={TIME.x + 22} y={BODE.y + BODE.h + 13} className="tick strong">
          {t("out")}
        </text>
        <text x={TIME.x + TIME.w} y={BODE.y + BODE.h + 13} className="tick" textAnchor="end">
          0.6 s
        </text>
        <path d={line(sig.noisy)} className="sig-in" />
        <path d={line(sig.clean)} className="sig-clean" />
        <path d={line(out)} className="sig-out" />
      </svg>
    </div>
  );
}
