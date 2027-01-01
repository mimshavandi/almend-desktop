// @fontsource-variable/jetbrains-mono (SIL OFL 1.1): Latin, Latin italic and Latin Extended, as ADR-0024 G.5a lists them.
import { faces } from "./face";
import css0 from "@fontsource-variable/jetbrains-mono/wght.css";
import css1 from "@fontsource-variable/jetbrains-mono/wght-italic.css";
import f0 from "@fontsource-variable/jetbrains-mono/files/jetbrains-mono-latin-wght-normal.woff2";
import f1 from "@fontsource-variable/jetbrains-mono/files/jetbrains-mono-latin-wght-italic.woff2";
import f2 from "@fontsource-variable/jetbrains-mono/files/jetbrains-mono-latin-ext-wght-normal.woff2";

export default faces([css0, css1], {
  "jetbrains-mono-latin-wght-normal.woff2": f0,
  "jetbrains-mono-latin-wght-italic.woff2": f1,
  "jetbrains-mono-latin-ext-wght-normal.woff2": f2,
});
