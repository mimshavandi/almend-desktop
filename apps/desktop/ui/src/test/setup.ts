import { configure } from "@testing-library/react";

// The App tests chain many renders and fake calls; under a full parallel run one `findBy`
// can pass Testing Library's 1 s default. A longer wait only delays reporting a real failure.
configure({ asyncUtilTimeout: 5_000 });
