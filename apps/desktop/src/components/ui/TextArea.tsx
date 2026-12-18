import type { FocusEvent } from "react";

type Props = {
  value: string;
  ariaLabel: string;
  readOnly?: boolean;
  onFocus?: (e: FocusEvent<HTMLTextAreaElement>) => void;
};

/** 轻量自研多行文本框（全应用唯一入口，替代裸原生 textarea）。 */
export default function TextArea({ value, ariaLabel, readOnly = false, onFocus }: Props) {
  return (
    <textarea
      className="diag-box"
      readOnly={readOnly}
      value={value}
      aria-label={ariaLabel}
      onFocus={onFocus}
    />
  );
}
