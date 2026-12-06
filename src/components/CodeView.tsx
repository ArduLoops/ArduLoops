import "./CodeView.css";
import CodeMirror from "@uiw/react-codemirror";
import { StreamLanguage } from "@codemirror/language";
import { json } from "@codemirror/legacy-modes/mode/javascript";
import { powerShell } from "@codemirror/legacy-modes/mode/powershell";
import { properties } from "@codemirror/legacy-modes/mode/properties";
import { shell } from "@codemirror/legacy-modes/mode/shell";
import { EditorView } from "@codemirror/view";

export type CodeLang = "json" | "parm" | "powershell" | "shell";

const MODES = {
  json: [StreamLanguage.define(json), EditorView.lineWrapping],
  parm: [StreamLanguage.define(properties), EditorView.lineWrapping],
  powershell: [StreamLanguage.define(powerShell), EditorView.lineWrapping],
  shell: [StreamLanguage.define(shell), EditorView.lineWrapping],
};

/** Read-only source with syntax colours, the whole text, wrapped. */
export function CodeView({ value, lang }: { value: string; lang: CodeLang }) {
  return (
    <div className="code-view">
      <CodeMirror value={value} height="auto" theme="dark" extensions={MODES[lang]} editable={false} readOnly basicSetup={{ foldGutter: lang === "json", highlightActiveLine: false }} />
    </div>
  );
}
