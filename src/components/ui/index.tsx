import { clsx } from "clsx";
import type { ButtonHTMLAttributes, InputHTMLAttributes, ReactNode } from "react";

/* ---------------------------------- GlassPanel --------------------------------- */

export function GlassPanel({
  className,
  children,
  as: Tag = "div",
}: {
  className?: string;
  children: ReactNode;
  as?: "div" | "section" | "aside" | "nav";
}) {
  return <Tag className={clsx("glass rounded-[var(--radius-tile)]", className)}>{children}</Tag>;
}

/* ------------------------------------ Button ----------------------------------- */

type Variant = "primary" | "secondary" | "ghost" | "danger";

export function Button({
  variant = "secondary",
  size = "md",
  className,
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: Variant; size?: "sm" | "md" }) {
  const base =
    "inline-flex items-center justify-center gap-2 font-medium rounded-xl whitespace-nowrap transition-all duration-150 active:scale-[0.98] disabled:opacity-50 disabled:pointer-events-none";
  const sizes = size === "sm" ? "h-8 px-3 text-[13px]" : "h-9 px-4 text-sm";
  const variants: Record<Variant, string> = {
    primary: "bg-brand-500 text-white hover:bg-brand-600 shadow-[0_6px_16px_rgba(51,102,255,0.28)]",
    secondary: "glass-2 text-[var(--text)] hover:bg-[var(--surface)]",
    ghost: "text-[var(--text-muted)] hover:text-[var(--text)] hover:bg-[var(--surface-2)]",
    danger: "bg-danger/10 text-danger hover:bg-danger/15 border border-danger/20",
  };
  return (
    <button className={clsx(base, sizes, variants[variant], className)} {...rest}>
      {children}
    </button>
  );
}

/* ------------------------------------ Input ------------------------------------ */

export function Input({ className, invalid, ...rest }: InputHTMLAttributes<HTMLInputElement> & { invalid?: boolean }) {
  return (
    <input
      className={clsx(
        "h-9 w-full rounded-xl px-3 text-sm bg-[var(--surface-solid)] border outline-none transition-colors",
        "placeholder:text-[var(--text-faint)] focus:border-brand-400",
        invalid ? "border-danger" : "border-[var(--border-strong)]",
        className,
      )}
      spellCheck={false}
      {...rest}
    />
  );
}

/* ------------------------------------ Toggle ----------------------------------- */

export function Toggle({
  checked,
  onChange,
  label,
  description,
  disabled,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label: string;
  description?: string;
  disabled?: boolean;
}) {
  return (
    <label className={clsx("flex items-start justify-between gap-4 py-2.5", disabled && "opacity-50")}>
      <span className="min-w-0">
        <span className="block text-sm font-medium">{label}</span>
        {description && <span className="block text-[12.5px] text-muted mt-0.5">{description}</span>}
      </span>
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        disabled={disabled}
        onClick={() => onChange(!checked)}
        className={clsx(
          "relative shrink-0 mt-0.5 h-6 w-11 rounded-full transition-colors duration-200",
          checked ? "bg-brand-500" : "bg-[var(--border-strong)]",
        )}
      >
        <span
          className={clsx(
            "absolute top-0.5 left-0.5 h-5 w-5 rounded-full bg-white shadow transition-transform duration-200",
            checked && "translate-x-5",
          )}
        />
      </button>
    </label>
  );
}

/* ------------------------------------ Badge ------------------------------------ */

export function Badge({
  tone = "neutral",
  children,
  className,
}: {
  tone?: "neutral" | "success" | "warning" | "danger" | "brand";
  children: ReactNode;
  className?: string;
}) {
  const tones = {
    neutral: "bg-[var(--surface-2)] text-[var(--text-muted)] border-[var(--border)]",
    success: "bg-success/12 text-success border-success/25",
    warning: "bg-warning/12 text-warning border-warning/25",
    danger: "bg-danger/12 text-danger border-danger/25",
    brand: "bg-brand-500/12 text-brand-500 border-brand-500/25",
  };
  return (
    <span
      className={clsx(
        "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11.5px] font-medium leading-4",
        tones[tone],
        className,
      )}
    >
      {children}
    </span>
  );
}

/* ---------------------------------- Field label -------------------------------- */

export function Field({
  label,
  hint,
  error,
  children,
  className,
}: {
  label: string;
  hint?: string;
  error?: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className={clsx("flex flex-col gap-1.5", className)}>
      <span className="text-[12.5px] font-medium text-muted">{label}</span>
      {children}
      {error ? (
        <span className="text-[12px] text-danger">{error}</span>
      ) : hint ? (
        <span className="text-[12px] text-faint">{hint}</span>
      ) : null}
    </div>
  );
}

/* ---------------------------------- Empty state -------------------------------- */

export function EmptyState({
  icon,
  title,
  description,
  action,
}: {
  icon?: ReactNode;
  title: string;
  description?: string;
  action?: ReactNode;
}) {
  return (
    <div className="h-full w-full flex flex-col items-center justify-center text-center p-10 gap-3">
      {icon && <div className="text-brand-400 opacity-80">{icon}</div>}
      <h2 className="text-base font-semibold">{title}</h2>
      {description && <p className="text-sm text-muted max-w-md">{description}</p>}
      {action}
    </div>
  );
}

/* ------------------------------------ Section ---------------------------------- */

export function Section({
  title,
  description,
  actions,
  children,
}: {
  title: string;
  description?: string;
  actions?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="glass-2 rounded-[var(--radius-tile)] p-5">
      <header className="flex items-start justify-between gap-4 mb-4">
        <div>
          <h3 className="text-[15px] font-semibold">{title}</h3>
          {description && <p className="text-[12.5px] text-muted mt-0.5">{description}</p>}
        </div>
        {actions}
      </header>
      {children}
    </section>
  );
}
