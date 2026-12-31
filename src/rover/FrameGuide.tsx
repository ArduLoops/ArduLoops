import type { AxisFocus, Band } from "../lib/gains";
import { useT } from "../i18n/i18n";
import type { RoverBuild } from "./cascade";

const DIM = "#5c6b7a";
const BODY = "#8b98a8";
const AMBER = "#ffb74d";
const CYAN = "#4fc3f7";
const LINE = "#3a4650";

const ink = (on: boolean, hot: string): string => (on ? hot : BODY);

/** From above, nose up; `turn` is the angle of what steers: the front wheels, or the rudder of a boat. */
function Top({ build, turn = 0 }: { build: RoverBuild; turn?: number }) {
  const wheel = (side: number, y: number, h: number, angle = 0) => (
    <rect key={`${side}/${y}`} x={side * 15 - 3} y={y - h / 2} width="6" height={h} rx="1.6" transform={angle ? `rotate(${angle} ${side * 15} ${y})` : undefined} />
  );
  return (
    <g fill="#1a1e24" stroke="currentColor" strokeWidth="1.35" strokeLinejoin="round">
      {build.boat ? (
        <>
          <rect x="-1.6" y="16" width="3.2" height="11" rx="1.2" transform={`rotate(${-turn} 0 17)`} />
          <path d="M0-24C9-15 12-5 12 4V18H-12V4C-12-5-9-15 0-24z" />
        </>
      ) : build.bal ? (
        <>
          {wheel(-1, 0, 20)}{wheel(1, 0, 20)}
          <rect x="-11" y="-7" width="22" height="14" rx="4" />
        </>
      ) : (
        <>
          <rect x="-10" y="-20" width="20" height="40" rx="4" />
          {[-1, 1].map((side) => <g key={side}>{wheel(side, -12.5, 13, turn)}{wheel(side, 13.5, 13)}</g>)}
        </>
      )}
      <polygon points={build.bal ? "0,-17 -5,-10 5,-10" : "0,-15 -5,-7 5,-7"} />
    </g>
  );
}

function Side({ build, lean = 0 }: { build: RoverBuild; lean?: number }) {
  return (
    <g fill="#1a1e24" stroke="currentColor" strokeWidth="1.35" strokeLinejoin="round">
      {build.boat ? (
        <>
          <path d="M-12 5v-12h16l7 12z" />
          <path d="M-34 5h68l-13 18h-48z" />
        </>
      ) : build.bal ? (
        <>
          <g transform={`rotate(${lean} 0 18)`}><rect x="-8" y="-24" width="16" height="42" rx="4" /></g>
          <circle cx="0" cy="18" r="10" />
        </>
      ) : (
        <>
          <path d="M-30 12v-14h14l8-10h18l6 10h14v14z" />
          <circle cx="-17" cy="13" r="8" />
          <circle cx="17" cy="13" r="8" />
        </>
      )}
    </g>
  );
}

/** Three small pictures under the map: the turn, the speed and the route, with the picked block's one lit. */
export function RoverGuide({ focus, band, build }: { focus: AxisFocus | null; band?: Band | null; build: RoverBuild }) {
  const t = useT();
  const outer = !focus && band === "outer";
  const inner = !focus && band === "inner";
  const turn = focus === "steer" || focus === "yaw" || inner;
  const speed = focus === "aspd" || focus === "lean" || inner;
  const route = focus === "nav" || focus === "ne" || outer;
  const mix = focus === "mix";
  // Under the wheels, or the waterline across the hull.
  const ground = build.bal ? 78 : build.boat ? 64 : 71;

  const hint =
    focus === "nav" || focus === "ne"
      ? t("The route moves a target along a smooth path; the position controller keeps the vehicle on it.")
      : focus === "yaw"
        ? t("Heading error or sideways acceleration becomes a turn rate. The turn rate loop does the rest.")
        : focus === "steer"
          ? t("Turn rate, °/s, into steering. Most of it is FF, so FF is tuned first.")
          : focus === "aspd"
            ? t("Speed, m/s, into throttle. The base comes from CRUISE_THROTTLE and CRUISE_SPEED.")
            : focus === "lean"
              ? t("Two wheels stand only while this loop runs. A lean forward makes it drive forward.")
              : focus === "mix"
                ? t("Steering and throttle shared between the outputs.")
                : focus === "cmd"
                  ? t("What the sticks mean depends on the mode: motors, a turn rate, a sideways acceleration or a direction.")
                  : t("The route outside, two loops inside: turn rate to steering, speed to throttle.");

  return (
    <div className="frames">
      <div className={turn || mix ? "frame on cyan" : "frame"}>
        <span className="cap">{t("top · turn rate")}</span>
        <svg viewBox="0 0 140 100" aria-hidden="true">
          {turn ? (
            <g fill="none" stroke={CYAN} strokeWidth="1.7" strokeLinecap="round">
              <path d="M 44 34 A 34 34 0 0 1 96 34" />
              <polygon points="99,38 90,34 97,28" fill={CYAN} stroke="none" />
            </g>
          ) : null}
          <g transform="translate(70 58)" color={ink(turn || mix, CYAN)}>
            <Top build={build} turn={turn || mix ? 24 : 0} />
          </g>
          <text x="104" y="30" fontSize="11" fill={turn ? CYAN : DIM}>{t("°/s")}</text>
          <text x="8" y="94" fontSize="9" fill={DIM}>{t("steering")}</text>
        </svg>
      </div>
      <div className={speed ? "frame on cyan" : "frame"}>
        <span className="cap">{build.bal ? t("side · balance") : t("side · speed")}</span>
        <svg viewBox="0 0 140 100" aria-hidden="true">
          <g transform="translate(62 50)" color={ink(speed, CYAN)}>
            <Side build={build} lean={build.bal && speed ? 12 : 0} />
          </g>
          <line x1="8" y1={ground} x2="132" y2={ground} stroke={LINE} strokeWidth="1.2" />
          {speed ? (
            <g stroke={CYAN} fill={CYAN} strokeWidth="1.7" strokeLinecap="round">
              <line x1="102" y1="46" x2="122" y2="46" />
              <polygon points="130,46 121,42 121,50" stroke="none" />
            </g>
          ) : null}
          <text x="108" y="38" fontSize="10" fill={speed ? CYAN : DIM}>V</text>
          <text x="8" y="94" fontSize="9" fill={DIM}>{build.bal ? t("lean → throttle") : t("speed → throttle")}</text>
        </svg>
      </div>
      <div className={route ? "frame on amber" : "frame"}>
        <span className="cap">{t("top · route")}</span>
        <svg viewBox="0 0 140 100" aria-hidden="true">
          <path d="M 28 96 L 28 44 Q 28 22 50 22 L 116 22" fill="none" stroke={route ? AMBER : LINE} strokeWidth="1.5" strokeDasharray="5 4" />
          <circle cx="28" cy="22" r="3" fill="none" stroke={route ? AMBER : DIM} strokeWidth="1.3" />
          <circle cx="116" cy="22" r="3" fill="none" stroke={route ? AMBER : DIM} strokeWidth="1.3" />
          {route ? (
            <g>
              <line x1="46" y1="70" x2="28" y2="50" stroke={AMBER} strokeWidth="1.5" />
              <circle cx="28" cy="50" r="3.4" fill={AMBER} stroke="#0c0e11" strokeWidth="1" />
            </g>
          ) : null}
          <g transform="translate(48 72) rotate(-14) scale(0.62)" color={ink(route, AMBER)}>
            <Top build={build} />
          </g>
          <text x="74" y="94" fontSize="9" fill={DIM}>{t("route → turn, speed")}</text>
        </svg>
      </div>
      <p className="frame-hint">{hint}</p>
    </div>
  );
}
