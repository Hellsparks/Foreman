import { memo, useEffect, useLayoutEffect, useRef } from "react";
import type { TextareaHTMLAttributes } from "react";
import { tokenize } from "./klipperSyntax";
import "./CodeArea.css";

/** Past this the file stays plain: a span per token would make typing lag. */
const MAX_PAINTED = 300_000;

const Line = memo(function Line({ text }: { text: string }) {
  return (
    <>
      {tokenize(text).map((t, i) =>
        t.kind === "plain" ? t.text : (
          <span key={i} className={`code-t--${t.kind}`}>
            {t.text}
          </span>
        ),
      )}
      {"\n"}
    </>
  );
});

type Props = TextareaHTMLAttributes<HTMLTextAreaElement> & { value: string; highlight: boolean };

/** The file editor's textarea. With `highlight`, a coloured copy of the text
 *  is painted over it; typing, selection and caret stay the textarea's. */
export function CodeArea({ highlight, className = "", value, onScroll, ...rest }: Props) {
  const input = useRef<HTMLTextAreaElement>(null);
  const paint = useRef<HTMLPreElement>(null);
  const code = useRef<HTMLElement>(null);
  const on = highlight && value.length <= MAX_PAINTED;

  /** Match the textarea's inner box (scrollbars excluded) and its scroll. */
  const sync = () => {
    const ta = input.current;
    const pre = paint.current;
    if (!ta || !pre || !code.current) return;
    pre.style.width = `${ta.clientWidth}px`;
    pre.style.height = `${ta.clientHeight}px`;
    code.current.style.transform = `translate(${-ta.scrollLeft}px, ${-ta.scrollTop}px)`;
  };
  useLayoutEffect(sync);
  useEffect(() => {
    if (!on || !input.current || typeof ResizeObserver === "undefined") return;
    const seen = new ResizeObserver(sync);
    seen.observe(input.current);
    return () => seen.disconnect();
  }, [on]);

  if (!on) return <textarea {...rest} className={className} value={value} onScroll={onScroll} />;

  return (
    <div className="code-wrap">
      <textarea
        {...rest}
        ref={input}
        className={`${className} code-wrap__input`}
        value={value}
        onScroll={(e) => {
          sync();
          onScroll?.(e);
        }}
      />
      <pre ref={paint} className={`${className} code-wrap__paint`} aria-hidden="true">
        <code ref={code}>
          {value.split("\n").map((line, i) => (
            <Line key={i} text={line} />
          ))}
        </code>
      </pre>
    </div>
  );
}
