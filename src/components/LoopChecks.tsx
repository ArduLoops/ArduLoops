import "./LoopChecks.css";
import { useT } from "../i18n/i18n";
import type { Sample } from "../mav/types";
import { usePicked } from "../mav/view";
import { LoopFrame, PID_COL } from "./LoopPids";

/** EKF_STATUS_REPORT innovation test ratios (√ of XKF4 SV, SP, SH, SM): under 1 the measurement is used. */
const EKF_RATIOS = [
  ["velocity_variance", "velocity"],
  ["pos_horiz_variance", "position"],
  ["pos_vert_variance", "height"],
  ["compass_variance", "compass"],
] as const;

function ekfWorst(s: Sample): { v: number; name: string; all: string } | null {
  const nums = s.live_nums;
  if (!nums) return null;
  let worst: { v: number; name: string } | null = null;
  const all: string[] = [];
  for (const [field, name] of EKF_RATIOS) {
    const v = nums[`EKF_STATUS_REPORT.${field}`];
    if (v == null || !Number.isFinite(v)) continue;
    all.push(`${name}=${v.toFixed(2)}`);
    if (!worst || v > worst.v) worst = { v: Math.round(v * 100) / 100, name };
  }
  return worst ? { ...worst, all: all.join(" · ") } : null;
}

/**
 * On an angle or position loop "actual" is the EKF's estimate, not a raw sensor: a block on the feedback line.
 * Its status is the worst innovation test ratio (XKF4 SV / SP / SH / SM): under 1 the EKF accepts the measurement,
 * from 1 it rejects it as an outlier.
 */
export function EkfBlock({ x, y, w, h }: { x: number; y: number; w: number; h: number }) {
  const t = useT();
  const r = usePicked(ekfWorst, (a, b) => a?.v === b?.v && a?.name === b?.name && a?.all === b?.all);
  const color = r == null ? PID_COL.gray : r.v >= 1 ? PID_COL.hot : r.v >= 0.5 ? PID_COL.amber : PID_COL.cyan;
  const status = r == null ? "—" : r.v >= 1 ? t("rejects") : r.v >= 0.5 ? t("doubts") : t("trusts");
  const all = r
    ? r.all
        .split(" · ")
        .map((p) => {
          const [n, v] = p.split("=");
          return `${t(n)} ${v}`;
        })
        .join(" · ")
    : "—";
  return (
    <g>
      <title>{t("Actual here is the EKF estimate, not a raw sensor. The EKF checks each measurement: under 1 it is used, from 1 it is thrown out. {all}", { all })}</title>
      <LoopFrame x={x} y={y} w={w} h={h} color={color} mark="struct" />
      <text x={x + 10} y={y + 15} fill={PID_COL.ink} fontSize="11" fontWeight="700">
        EKF
      </text>
      <text x={x + w - 8} y={y + 15} textAnchor="end" fill={color} fontSize="11" fontWeight="700">
        {status}
      </text>
      <text x={x + 10} y={y + 32} fill={PID_COL.dim} fontSize="9.5">
        {r ? t("{name} {v} · limit 1", { name: t(r.name), v: r.v.toFixed(2) }) : t("sensors → estimate")}
      </text>
    </g>
  );
}

/**
 * Yaw imbalance (ArduCopter/crash_check.cpp): the yaw rate I term held above 75% of IMAX means the frame keeps
 * pulling one way, usually a motor that is not vertical. A heuristic, not a PID setting.
 */
export function YawImbalance() {
  const t = useT();
  const v = usePicked((s) => {
    const imax = s.params?.ATC_RAT_YAW_IMAX;
    if (s.yaw_i == null || !(imax != null && imax > 0)) return null;
    return Math.round((Math.abs(s.yaw_i) / imax) * 100);
  });
  if (v == null) return null;
  const pct = Math.min(100, v);
  return (
    <div className={v >= 75 ? "yaw-imb bad" : v >= 50 ? "yaw-imb warn" : "yaw-imb"}>
      <span className="yaw-imb-name">{t("Yaw imbalance")}</span>
      <span className="yaw-imb-bar">
        <i style={{ width: `${pct}%` }} />
        <em style={{ left: "75%" }} />
      </span>
      <b>{t("I {v}% of IMAX · warns at 75%", { v })}</b>
    </div>
  );
}
