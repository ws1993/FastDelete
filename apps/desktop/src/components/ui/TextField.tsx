type Props = {
  label: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  hint?: string;
  error?: string | null;
  type?: "text" | "password";
  disabled?: boolean;
  autoFocus?: boolean;
  name?: string;
};

/** 轻量自研输入框（全应用唯一入口，替代裸原生 input）。 */
export default function TextField({
  label,
  value,
  onChange,
  placeholder,
  hint,
  error,
  type = "text",
  disabled = false,
  autoFocus = false,
  name,
}: Props) {
  return (
    <label className="field">
      <span className="field-label">{label}</span>
      <input
        className={`input${error ? " invalid" : ""}`}
        name={name}
        type={type}
        value={value}
        placeholder={placeholder}
        disabled={disabled}
        autoFocus={autoFocus}
        spellCheck={false}
        onChange={(e) => onChange(e.target.value)}
      />
      {error ? (
        <span className="field-error" role="alert">
          {error}
        </span>
      ) : hint ? (
        <span className="field-hint">{hint}</span>
      ) : null}
    </label>
  );
}
