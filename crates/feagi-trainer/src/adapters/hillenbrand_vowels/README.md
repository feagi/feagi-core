# Hillenbrand vowels adapter

Reads an unpacked Hillenbrand et al. (1995) tree. The Trainer does not download it.

## Layout

- Wav tokens sit flat in the root, or in `men/`, `women/`, and `kids/`. The stem is five
  characters: group letter (`m` man, `w` woman, `b` boy, `g` girl), two-digit talker number,
  vowel code. The code list is read from `vowdata.dat` (the published header uses `ei` for
  "haid"). The speaker id is the letter plus those two digits. Missing talker numbers are
  not an error. A file in a group folder whose letter does not belong there cannot be placed.
- `timedata.dat` or `timedata.dat.txt` (not both) sits in the root. Column roles are read
  from the `Name = meaning` header. The published header does not state a unit. The unit is
  the one `vowdata.dat` declares for `col2` (duration). `End - Start` must match that
  duration for every shared token, within 1 ms. A disagreement stops the load.
- `misid.dat`, when present, lists misidentified tokens. They are left out unless
  `include_misidentified` is true.

A file that cannot be placed is listed on the validation report. It is not emitted, and
`stream` fails while any such file remains. Group and vowel filters are the caller's
config: those tokens are counted as excluded, not as unplaceable.

## Split

Held-out is by speaker, inside each chosen group (`adult_men`, `adult_women`, `children`
= boy and girl). The count is `round(speakers * fraction)`. No speaker is in both splits.
