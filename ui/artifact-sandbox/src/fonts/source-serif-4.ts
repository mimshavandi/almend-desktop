// @fontsource-variable/source-serif-4 (SIL OFL 1.1): Latin, Latin italic and Latin Extended, as ADR-0024 G.5a lists them.
import { faces } from "./face";
import css0 from "@fontsource-variable/source-serif-4/wght.css";
import css1 from "@fontsource-variable/source-serif-4/wght-italic.css";
import f0 from "@fontsource-variable/source-serif-4/files/source-serif-4-latin-wght-normal.woff2";
import f1 from "@fontsource-variable/source-serif-4/files/source-serif-4-latin-wght-italic.woff2";
import f2 from "@fontsource-variable/source-serif-4/files/source-serif-4-latin-ext-wght-normal.woff2";

export default faces([css0, css1], {
  "source-serif-4-latin-wght-normal.woff2": f0,
  "source-serif-4-latin-wght-italic.woff2": f1,
  "source-serif-4-latin-ext-wght-normal.woff2": f2,
});
