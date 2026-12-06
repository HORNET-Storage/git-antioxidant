#!/usr/bin/env bash
set -eu -o pipefail

# Objects to be read as streams, each larger than the 64 KiB that a stream reads of its file at a time, with what Git
# gives of each, the reference:
#
# * `good/`: `packed.txt`, which one pack stores whole, as its `-delta` attribute keeps Git from storing it as a delta,
#   and two versions of `versioned.txt` in the same pack, one of which `git repack` stores as a delta of the other; then
#   `loose.txt`, a loose object, committed after the repack.
# * `faults/`: a copy of `good/` in which one byte in the middle of the compressed bytes of `loose.txt`'s loose file,
#   and one in the middle of the compressed bytes of `packed.txt`'s entry, are changed. Their headers are left whole,
#   so that a stream of each starts, and meets the fault in the middle of the object.
#
# `expected/<name>.id` holds the id of each object, and `expected/<name>` what `git cat-file blob` gives of it, for the
# names `loose`, `packed`, `old` and `new`, the two versions of `versioned.txt`.

# lines <seed> <count> writes <count> numbered lines of words that the generator of <seed> chooses.
lines() {
  awk -v x="$1" -v count="$2" 'BEGIN {
    n = split("stream piece object pack entry loose delta base read fault zlib block header size", word, " ")
    for (line = 1; line <= count; line++) {
      x = (x * 75 + 74) % 65537
      printf "%d %s %s %s\n", line, word[x % n + 1], word[int(x / 7) % n + 1], word[int(x / 49) % n + 1]
    }
  }'
}

# flip <file> <position> changes the byte of <file> at <position> to its complement.
flip() {
  local byte
  byte=$(od -An -tu1 -j "$2" -N1 "$1" | tr -d ' ')
  chmod u+w "$1"
  printf "\\$(printf '%03o' $((255 - byte)))" | dd of="$1" bs=1 seek="$2" count=1 conv=notrunc 2> /dev/null
}

git init -q good
(
  cd good
  echo 'packed.txt -delta' > .gitattributes
  lines 1 12000 > packed.txt
  lines 2 12000 > versioned.txt
  git add .gitattributes packed.txt versioned.txt
  git commit -q -m one
  lines 2 12000 | sed -e 's/^\(1[0-9]00\) .*/\1 changed in the second version/' > versioned.txt
  git commit -q -am two
  git -c pack.threads=1 repack -q -a -d -f
  lines 3 12000 > loose.txt
  git add loose.txt
  git commit -q -m three
)

mkdir expected
record() {
  git -C good rev-parse "$2" > "expected/$1.id"
  git -C good cat-file blob "$(cat "expected/$1.id")" > "expected/$1"
}
record loose HEAD:loose.txt
record packed HEAD:packed.txt
record old HEAD~2:versioned.txt
record new HEAD:versioned.txt

cp -R good faults
loose_id=$(cat expected/loose.id)
loose_file="faults/.git/objects/${loose_id:0:2}/${loose_id:2}"
flip "$loose_file" $(($(wc -c < "$loose_file") / 2))

index=$(ls faults/.git/objects/pack/*.idx)
packed_id=$(cat expected/packed.id)
# A whole object's line: <id> <type> <size> <size in the pack> <offset in the pack>.
read -r _ _ _ in_pack offset < <(git -C faults verify-pack -v "${index#faults/}" | grep "^$packed_id ")
flip "${index%.idx}.pack" $((offset + in_pack / 2))
