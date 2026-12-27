/// The entries that `bashrs build` refuses, because it has no translation for them (#1387): an index
/// of an index (`a[i][j]`), a block or a closure as a value, and a bool function that also prints.
/// Up to 8.1.0 they became scripts that did something else, and counted as passed. They stay in the
/// corpus and count as failed. Take an entry off this list when `build` learns its form.
const REFUSED_ENTRIES: [&str; 37] = [
    "B-1195", "B-1197", "B-1227", "B-1228", "B-1240", "B-1280", "B-1286", "B-1383", "B-1685",
    "B-14409", "B-14412", "B-14469", "B-14622", "B-15210", "B-15217", "B-15220", "B-15284",
    "B-15677", "B-15683", "B-15685", "B-15686", "B-15688", "B-15689", "B-15693", "B-15697",
    "B-15698", "B-15700", "B-15701", "B-15702", "B-15703", "B-15704", "B-15705", "B-15706",
    "B-15707", "B-15708", "B-15709", "B-16568",
];
