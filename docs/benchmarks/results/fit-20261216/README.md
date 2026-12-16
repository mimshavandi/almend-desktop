# `dn fit` output, 2026-12-16

Raw `dn fit <file> --unified --ram-gb N --json` output (`dn` 0.1.0, built from this repository's main at the time), for 16 GB and 8 GB unified-memory Macs. `ram16` and `ram8` in each file name give N. The model path is reduced to the file name. The GPU budget on a unified-memory Mac is two thirds of RAM (10.67 GiB at 16 GB, 5.33 GiB at 8 GB). Sizes in the JSON are bytes; the report quotes GiB (bytes / 2^30).

The estimate is ours and was not checked on a real 16 GB or 8 GB machine.
