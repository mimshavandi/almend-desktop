// @fontsource-variable/fraunces (SIL OFL 1.1): Latin, Latin italic and Latin Extended, as ADR-0024 G.5a lists them.
import { faces } from "./face";
import css0 from "@fontsource-variable/fraunces/wght.css";
import css1 from "@fontsource-variable/fraunces/wght-italic.css";
import f0 from "@fontsource-variable/fraunces/files/fraunces-latin-wght-normal.woff2";
import f1 from "@fontsource-variable/fraunces/files/fraunces-latin-wght-italic.woff2";
import f2 from "@fontsource-variable/fraunces/files/fraunces-latin-ext-wght-normal.woff2";

export default faces([css0, css1], {
  "fraunces-latin-wght-normal.woff2": f0,
  "fraunces-latin-wght-italic.woff2": f1,
  "fraunces-latin-ext-wght-normal.woff2": f2,
});
