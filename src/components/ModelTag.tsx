import "./ModelTag.css";
import { useT } from "../i18n/i18n";
import { MODEL_LABEL, type ModelKind } from "../lib/gains";

/** The kind of rule a block runs, as a small chip next to the pane title. */
export function ModelTag({ kind }: { kind: ModelKind | undefined }) {
  const t = useT();
  if (!kind) return null;
  return <span className={`model-tag mk-${kind}`}>{t(MODEL_LABEL[kind])}</span>;
}

/** Map legend entries for the kinds that get a dot on the map. Maths is the default and stays unmarked. */
export function ModelKey({ kinds }: { kinds: ModelKind[] }) {
  const t = useT();
  const shown = (["law", "model", "heuristic"] as const).filter((k) => kinds.includes(k));
  if (!shown.length) return null;
  return (
    <>
      {shown.map((k) => (
        <span key={k} className={`k-model mk-${k}`}>
          {t(MODEL_LABEL[k])}
        </span>
      ))}
    </>
  );
}

/** Kinds marked on a map card: everything but the maths default. */
export function markedKind(kind: ModelKind | undefined): ModelKind | null {
  return kind && kind !== "math" ? kind : null;
}
