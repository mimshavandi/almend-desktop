// The artifact kit, `@almend/ui` (ADR-0040 §6): ready-made React parts for artifacts, styled by the
// starter tokens (kit.css). The structure (variants, slots) follows shadcn/ui (MIT); behaviour
// comes from Radix primitives (MIT). Importing it adds one `<style id="dn-kit">` to the page, in a
// cascade layer below any page CSS.
import * as RadixDialog from "@radix-ui/react-dialog";
import * as RadixSelect from "@radix-ui/react-select";
import * as RadixSlider from "@radix-ui/react-slider";
import { Slot } from "@radix-ui/react-slot";
import * as RadixSwitch from "@radix-ui/react-switch";
import * as RadixTabs from "@radix-ui/react-tabs";
import { cva, type VariantProps } from "class-variance-authority";
import { clsx, type ClassValue } from "clsx";
import {
  createContext,
  forwardRef,
  useContext,
  useId,
  type ButtonHTMLAttributes,
  type ComponentPropsWithoutRef,
  type ElementRef,
  type HTMLAttributes,
  type InputHTMLAttributes,
  type ReactNode,
  type TdHTMLAttributes,
  type TextareaHTMLAttributes,
  type ThHTMLAttributes,
} from "react";
import css from "./kit.css";

if (typeof document !== "undefined" && !document.getElementById("dn-kit")) {
  const style = document.createElement("style");
  style.id = "dn-kit";
  style.textContent = css;
  // First in the head, so a page's own styles and Tailwind's layers come after and win.
  document.head.prepend(style);
}

const cx = (...a: ClassValue[]) => clsx(a);

/* Button */
const button = cva("dnk-btn", {
  variants: {
    variant: { primary: "", secondary: "dnk-btn-secondary", outline: "dnk-btn-outline", ghost: "dnk-btn-ghost", danger: "dnk-btn-danger" },
    size: { sm: "dnk-btn-sm", md: "", lg: "dnk-btn-lg", icon: "dnk-btn-icon" },
  },
  defaultVariants: { variant: "primary", size: "md" },
});
export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement>, VariantProps<typeof button> {
  /** Render the child element (a link, say) with the button's look instead of a `<button>`. */
  asChild?: boolean;
}
export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { variant, size, asChild, className, type, ...rest },
  ref,
) {
  const Comp = asChild ? Slot : "button";
  return <Comp ref={ref} type={asChild ? type : (type ?? "button")} className={cx(button({ variant, size }), className)} {...rest} />;
});

/* Badge */
const badge = cva("dnk-badge", {
  variants: { variant: { default: "", outline: "dnk-badge-outline", success: "dnk-badge-success", warning: "dnk-badge-warning", danger: "dnk-badge-danger" } },
  defaultVariants: { variant: "default" },
});
export interface BadgeProps extends HTMLAttributes<HTMLSpanElement>, VariantProps<typeof badge> {}
export function Badge({ variant, className, ...rest }: BadgeProps) {
  return <span className={cx(badge({ variant }), className)} {...rest} />;
}

/* Card */
export const Card = forwardRef<HTMLDivElement, HTMLAttributes<HTMLDivElement>>(function Card({ className, ...rest }, ref) {
  return <div ref={ref} className={cx("dnk-card", className)} {...rest} />;
});
export function CardHeader({ className, ...rest }: HTMLAttributes<HTMLDivElement>) {
  return <div className={cx("dnk-card-header", className)} {...rest} />;
}
export function CardTitle({ className, ...rest }: HTMLAttributes<HTMLHeadingElement>) {
  return <h3 className={cx("dnk-card-title", className)} {...rest} />;
}
export function CardDescription({ className, ...rest }: HTMLAttributes<HTMLParagraphElement>) {
  return <p className={cx("dnk-card-description", className)} {...rest} />;
}
export function CardContent({ className, ...rest }: HTMLAttributes<HTMLDivElement>) {
  return <div className={cx("dnk-card-content", className)} {...rest} />;
}
export function CardFooter({ className, ...rest }: HTMLAttributes<HTMLDivElement>) {
  return <div className={cx("dnk-card-footer", className)} {...rest} />;
}

/* Tabs */
export const Tabs = RadixTabs.Root;
export const TabsList = forwardRef<ElementRef<typeof RadixTabs.List>, ComponentPropsWithoutRef<typeof RadixTabs.List>>(function TabsList({ className, ...rest }, ref) {
  return <RadixTabs.List ref={ref} className={cx("dnk-tabs-list", className)} {...rest} />;
});
export const TabsTrigger = forwardRef<ElementRef<typeof RadixTabs.Trigger>, ComponentPropsWithoutRef<typeof RadixTabs.Trigger>>(function TabsTrigger({ className, ...rest }, ref) {
  return <RadixTabs.Trigger ref={ref} className={cx("dnk-tab", className)} {...rest} />;
});
export const TabsContent = forwardRef<ElementRef<typeof RadixTabs.Content>, ComponentPropsWithoutRef<typeof RadixTabs.Content>>(function TabsContent({ className, ...rest }, ref) {
  return <RadixTabs.Content ref={ref} className={cx("dnk-tabs-content", className)} {...rest} />;
});

/* Segmented buttons: a group where one is pressed (difficulty, view, unit). */
export interface SegmentedProps<T extends string> extends Omit<HTMLAttributes<HTMLDivElement>, "onChange"> {
  value: T;
  onValueChange: (value: T) => void;
  options: readonly { value: T; label: ReactNode }[];
}
export function Segmented<T extends string>({ value, onValueChange, options, className, ...rest }: SegmentedProps<T>) {
  return (
    <div role="group" className={cx("dnk-seg", className)} {...rest}>
      {options.map((o) => (
        <button key={o.value} type="button" aria-pressed={o.value === value} onClick={() => onValueChange(o.value)}>
          {o.label}
        </button>
      ))}
    </div>
  );
}

/* Field: a label, one control, a hint and an error. The control inside reads its id from here. */
const FieldContext = createContext<{ id: string; describedBy: string | undefined; invalid: boolean } | null>(null);
export interface FieldProps extends Omit<HTMLAttributes<HTMLDivElement>, "children"> {
  label: ReactNode;
  hint?: ReactNode;
  /** An error message; the control is marked invalid while it is set. */
  error?: ReactNode;
  children: ReactNode;
}
export function Field({ label, hint, error, children, className, ...rest }: FieldProps) {
  const id = useId();
  const describedBy = [error ? `${id}-error` : undefined, hint ? `${id}-hint` : undefined].filter(Boolean).join(" ") || undefined;
  return (
    <FieldContext.Provider value={{ id, describedBy, invalid: Boolean(error) }}>
      <div className={cx("dnk-field", className)} {...rest}>
        <label className="dnk-label" id={`${id}-label`} htmlFor={id}>
          {label}
        </label>
        {children}
        {hint ? (
          <span className="dnk-hint" id={`${id}-hint`}>
            {hint}
          </span>
        ) : null}
        {error ? (
          <span className="dnk-error" id={`${id}-error`} role="alert">
            {error}
          </span>
        ) : null}
      </div>
    </FieldContext.Provider>
  );
}
function useFieldProps() {
  const f = useContext(FieldContext);
  return f ? { id: f.id, "aria-describedby": f.describedBy, "aria-invalid": f.invalid || undefined } : {};
}
export const Input = forwardRef<HTMLInputElement, InputHTMLAttributes<HTMLInputElement>>(function Input({ className, ...rest }, ref) {
  return <input ref={ref} className={cx("dnk-input", className)} {...useFieldProps()} {...rest} />;
});
export const Textarea = forwardRef<HTMLTextAreaElement, TextareaHTMLAttributes<HTMLTextAreaElement>>(function Textarea({ className, ...rest }, ref) {
  return <textarea ref={ref} className={cx("dnk-input dnk-textarea", className)} {...useFieldProps()} {...rest} />;
});

/* Select: a list of options, drawn by Radix so it works by keyboard and screen reader. */
export interface SelectProps {
  value?: string;
  defaultValue?: string;
  onValueChange?: (value: string) => void;
  options: readonly { value: string; label: ReactNode; disabled?: boolean }[];
  placeholder?: string;
  disabled?: boolean;
  /** Submitted with a surrounding form. */
  name?: string;
  required?: boolean;
  className?: string;
  "aria-label"?: string;
}
export function Select({ options, placeholder, className, "aria-label": label, ...root }: SelectProps) {
  const f = useFieldProps();
  return (
    <RadixSelect.Root {...root}>
      <RadixSelect.Trigger className={cx("dnk-select-trigger", className)} aria-label={label} {...f}>
        <RadixSelect.Value placeholder={placeholder} />
        <RadixSelect.Icon aria-hidden>▾</RadixSelect.Icon>
      </RadixSelect.Trigger>
      <RadixSelect.Portal>
        <RadixSelect.Content className="dnk-select-content" position="popper" sideOffset={4}>
          <RadixSelect.Viewport className="dnk-select-viewport">
            {options.map((o) => (
              <RadixSelect.Item key={o.value} value={o.value} disabled={o.disabled ?? false} className="dnk-select-item">
                <RadixSelect.ItemText>{o.label}</RadixSelect.ItemText>
              </RadixSelect.Item>
            ))}
          </RadixSelect.Viewport>
        </RadixSelect.Content>
      </RadixSelect.Portal>
    </RadixSelect.Root>
  );
}

/* Slider and Switch */
export const Slider = forwardRef<ElementRef<typeof RadixSlider.Root>, ComponentPropsWithoutRef<typeof RadixSlider.Root>>(function Slider({ className, ...rest }, ref) {
  const f = useContext(FieldContext);
  const n = (rest.value ?? rest.defaultValue ?? [0]).length;
  return (
    <RadixSlider.Root ref={ref} className={cx("dnk-slider", className)} {...rest}>
      <RadixSlider.Track className="dnk-track">
        <RadixSlider.Range className="dnk-range" />
      </RadixSlider.Track>
      {Array.from({ length: n }, (_, i) => (
        // The thumb is the control: it carries the name and the Field's links.
        <RadixSlider.Thumb
          key={i}
          className="dnk-thumb"
          {...(f ? { id: i === 0 ? f.id : `${f.id}-${i}`, "aria-labelledby": `${f.id}-label`, "aria-describedby": f.describedBy, "aria-invalid": f.invalid || undefined } : {})}
          {...(rest["aria-label"] ? { "aria-label": rest["aria-label"] } : {})}
        />
      ))}
    </RadixSlider.Root>
  );
});
export const Switch = forwardRef<ElementRef<typeof RadixSwitch.Root>, ComponentPropsWithoutRef<typeof RadixSwitch.Root>>(function Switch({ className, ...rest }, ref) {
  return (
    <RadixSwitch.Root ref={ref} className={cx("dnk-sw", className)} {...useFieldProps()} {...rest}>
      <RadixSwitch.Thumb className="dnk-sw-thumb" />
    </RadixSwitch.Root>
  );
});

/* Table */
export const Table = forwardRef<HTMLTableElement, HTMLAttributes<HTMLTableElement>>(function Table({ className, ...rest }, ref) {
  return (
    <div className="dnk-table-wrap">
      <table ref={ref} className={cx("dnk-table", className)} {...rest} />
    </div>
  );
});
export const TableHeader = forwardRef<HTMLTableSectionElement, HTMLAttributes<HTMLTableSectionElement>>(function TableHeader(p, ref) {
  return <thead ref={ref} {...p} />;
});
export const TableBody = forwardRef<HTMLTableSectionElement, HTMLAttributes<HTMLTableSectionElement>>(function TableBody(p, ref) {
  return <tbody ref={ref} {...p} />;
});
export const TableRow = forwardRef<HTMLTableRowElement, HTMLAttributes<HTMLTableRowElement>>(function TableRow(p, ref) {
  return <tr ref={ref} {...p} />;
});
export const TableHead = forwardRef<HTMLTableCellElement, ThHTMLAttributes<HTMLTableCellElement> & { numeric?: boolean }>(function TableHead({ numeric, className, ...rest }, ref) {
  return <th ref={ref} className={cx(numeric && "dnk-num", className)} {...rest} />;
});
export const TableCell = forwardRef<HTMLTableCellElement, TdHTMLAttributes<HTMLTableCellElement> & { numeric?: boolean }>(function TableCell({ numeric, className, ...rest }, ref) {
  return <td ref={ref} className={cx(numeric && "dnk-num", className)} {...rest} />;
});

/* Stat tile: a label, a big value and, optionally, a change. With a `trend`, the change gets an arrow and a hidden word as well as its colour (`up` success, `down` danger); without one it is neutral. */
export interface StatTileProps extends Omit<HTMLAttributes<HTMLDivElement>, "children"> {
  label: ReactNode;
  value: ReactNode;
  change?: ReactNode;
  trend?: "up" | "down";
}
export function StatTile({ label, value, change, trend, className, ...rest }: StatTileProps) {
  return (
    <div className={cx("dnk-stat", className)} {...rest}>
      <div className="dnk-stat-label">{label}</div>
      <div className="dnk-stat-value">{value}</div>
      {change !== undefined ? (
        <div className={cx("dnk-stat-change", trend === "up" && "dnk-stat-up", trend === "down" && "dnk-stat-down")}>
          {trend ? <span aria-hidden="true">{trend === "up" ? "▲ " : "▼ "}</span> : null}
          {trend ? <span className="dnk-sr">{trend === "up" ? "Up " : "Down "}</span> : null}
          {change}
        </div>
      ) : null}
    </div>
  );
}
/** A row of stat tiles that wraps to the width. */
export function Stats({ className, ...rest }: HTMLAttributes<HTMLDivElement>) {
  return <div className={cx("dnk-stats", className)} {...rest} />;
}

/* Toolbar and the full-window app layout */
export function Toolbar({ title, children, className, ...rest }: Omit<HTMLAttributes<HTMLElement>, "title"> & { title?: ReactNode }) {
  return (
    <header className={cx("dnk-toolbar", className)} {...rest}>
      {title !== undefined ? <h1 className="dnk-toolbar-title">{title}</h1> : null}
      {children}
    </header>
  );
}
/** A column filling the window: the toolbar (if any) on top, the content below it. */
export function AppLayout({ toolbar, children, className, ...rest }: HTMLAttributes<HTMLDivElement> & { toolbar?: ReactNode }) {
  return (
    <div className={cx("dnk-app", className)} {...rest}>
      {toolbar}
      <main className="dnk-app-main">{children}</main>
    </div>
  );
}

/* Dialog */
export const Dialog = RadixDialog.Root;
export const DialogTrigger = RadixDialog.Trigger;
export const DialogClose = RadixDialog.Close;
export interface DialogContentProps extends Omit<ComponentPropsWithoutRef<typeof RadixDialog.Content>, "title"> {
  title: ReactNode;
  description?: ReactNode;
}
export const DialogContent = forwardRef<ElementRef<typeof RadixDialog.Content>, DialogContentProps>(function DialogContent(
  { title, description, children, className, ...rest },
  ref,
) {
  return (
    <RadixDialog.Portal>
      <RadixDialog.Overlay className="dnk-scrim" />
      <RadixDialog.Content ref={ref} className={cx("dnk-dialog", className)} {...(description === undefined ? { "aria-describedby": undefined } : {})} {...rest}>
        <RadixDialog.Title className="dnk-card-title">{title}</RadixDialog.Title>
        {description !== undefined ? <RadixDialog.Description className="dnk-card-description">{description}</RadixDialog.Description> : null}
        {children}
      </RadixDialog.Content>
    </RadixDialog.Portal>
  );
});
export function DialogFooter({ className, ...rest }: HTMLAttributes<HTMLDivElement>) {
  return <div className={cx("dnk-dialog-footer", className)} {...rest} />;
}
