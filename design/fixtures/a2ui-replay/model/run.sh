#!/bin/sh
set -euC

die() { printf 'blocked: %s\n' "$1" >&2; exit 3; }

[ $# -eq 1 ] && [ -n "$1" ] || die 'usage: TLA2TOOLS_JAR=<jar> sh run.sh <new output dir>'
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)

JAR=${TLA2TOOLS_JAR:-}
[ -n "$JAR" ] || die 'set TLA2TOOLS_JAR to an existing tla2tools.jar'
[ -f "$JAR" ] && [ -r "$JAR" ] || die "missing jar: $JAR"
JAR=$(CDPATH= cd -- "$(dirname -- "$JAR")" && pwd -P)/$(basename -- "$JAR")
case $JAR in *:*) die "jar path contains a colon: $JAR" ;; esac

JAVA=$(command -v -- "${JAVA:-java}") || die 'java not found'
case $JAVA in /*) ;; *) JAVA=$PWD/$JAVA ;; esac
unset JAVA_TOOL_OPTIONS JDK_JAVA_OPTIONS _JAVA_OPTIONS

if command -v sha256sum >/dev/null 2>&1; then sha() { sha256sum "$@"; }
elif command -v shasum >/dev/null 2>&1; then sha() { shasum -a 256 "$@"; }
else die 'sha256sum or shasum not found'; fi

PARENT=$(CDPATH= cd -- "$(dirname -- "$1")" && pwd -P) || die "missing parent directory: $1"
dir=$PARENT
while :; do
  [ ! -e "$dir/.git" ] || die "output must be outside a git checkout: $dir"
  [ "$dir" != / ] || break
  dir=$(dirname -- "$dir")
done
OUT=$PARENT/$(basename -- "$1")
mkdir -- "$OUT" || die "output must not exist yet: $OUT"
cd -- "$OUT"
mkdir cfg logs meta tmp home
cp -- "$HERE/Session.tla" "$HERE/mutants.txt" "$HERE/run.sh" .

head_of() {
  cat <<P
SPECIFICATION $1
CONSTANTS
  Bots = {b1, b2}
  NoBot = NoBot
  Actor = s1
  Bystander = s2
  Clicking = $2
  Requesting = $3
  Perms = $4
  EmptyStart = $5
  MaxDamage = $6
  Finite = $7
  Observe = $8
  Mutant = "$9"
CHECK_DEADLOCK FALSE
P
}
reduced() { printf 'SYMMETRY Symmetry\nVIEW view\n'; }
safety() {
  { head_of Spec "$3" "$3" '{TRUE, FALSE}' TRUE 1 FALSE TRUE "$2"
    printf 'VIEW view\n'
    printf 'INVARIANTS\n'
    printf '  %s\n' TypeOK NoStaleReopen BlockedUntilFreshFull NoReopenSubmitted \
      NoDuplicateWrite NoReadOnlySend ScreenMatchesServer
    printf 'PROPERTIES\n'
    printf '  %s\n' DamageKeepsScreen OnlyTargetChanges NoNeedlessBlock OnlyTapSends \
      OwedUntilAccepted
  } > "cfg/$1.cfg"
}
live() {
  { head_of "$3" '{}' '{s1}' '{TRUE}' "$4" 2 TRUE FALSE "$2"
    printf 'PROPERTIES Recovers\n'; } > "cfg/$1.cfg"
}
mutant() {
  { head_of Spec '{s1}' '{s1, s2}' '{TRUE, FALSE}' TRUE 1 FALSE TRUE "$1"; reduced
    printf '%s %s\n' "$2" "$3"; } > "cfg/mut-$1-$3.cfg"
}
witness() {
  { head_of "$4" '{s1}' '{s1}' '{TRUE}' TRUE 1 "$5" TRUE none; reduced
    printf '%s %s\n' "$2" "$3"; } > "cfg/$1.cfg"
}
rejected() {
  { head_of "$2" '{s1}' '{s1}' '{TRUE}' TRUE 1 TRUE TRUE "$3"
    printf 'PROPERTIES RejectedKeepsOwed\n'; } > "cfg/$1.cfg"
}

safety safety-good none '{s1}'
safety safety-cross none '{s2}'
safety safety-neverRelease neverRelease '{s1}'
live live-good none FairSpec TRUE
live live-neverRelease neverRelease FairSpec TRUE
live live-offlineForever none OfflineForeverSpec FALSE
while read -r name kind monitor; do mutant "$name" "$kind" "$monitor"; done < mutants.txt
witness wit-release PROPERTIES NeverReleased Spec FALSE
witness wit-write INVARIANTS NeverWrittenAfterRecovery AfterAmbiguousSpec TRUE
witness wit-offlineOther INVARIANTS NeverIndependentOffline Spec FALSE
rejected late-good LateDeliverySpec none
rejected late-rejectedSettles LateDeliverySpec rejectedSettles
rejected older-good OlderDeliverySpec none
rejected older-rejectedSettles OlderDeliverySpec rejectedSettles
sha Session.tla mutants.txt run.sh "$JAR" cfg/*.cfg > inputs.sha256

total=0
bad=0
printf 'run\texpected\tresult\texit\tdistinct\tqueue\n' > results.tsv

tlc() {
  total=$((total + 1))
  run=$(printf '%02d-%s' "$total" "$1")
  log=logs/$run.log
  code=0
  "$JAVA" -Xmx640m -XX:MaxDirectMemorySize=128m -XX:+UseSerialGC \
    -Djava.io.tmpdir="$OUT/tmp" -Duser.home="$OUT/home" \
    -cp "$JAR" tlc2.TLC -workers 1 -seed 1920 -fp 0 -noGenerateSpecTE \
    -metadir "$OUT/meta/$run" -config "cfg/$1.cfg" Session.tla \
    < /dev/null > "$log" 2>&1 || code=$?
  counts=$(sed -n 's/^[0-9][0-9]* states generated, \([0-9][0-9]*\) distinct states found, \([0-9][0-9]*\) states left on queue\.$/\1 \2/p' "$log")
  case $counts in
    *' '*' '*|'') distinct=0 queue=unknown ;;
    *) distinct=${counts% *} queue=${counts#* } ;;
  esac
  errors=$(grep -c '^Error: .* violated' "$log" || :)
}
record() {
  [ "$2" = ok ] || bad=$((bad + 1))
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$run" "$1" "$2" "$code" "$distinct" "$queue" | tee -a results.tsv
}
pass() {
  tlc "$1"
  verdict=MISMATCH
  if [ "$code" -eq 0 ] && [ "$distinct" -eq "$2" ] && [ "$queue" = 0 ] \
    && grep -Fqx 'Model checking completed. No error has been found.' "$log" \
    && ! grep -q '^Error:' "$log"
  then verdict=ok; fi
  record "pass:$2" "$verdict"
}
fail() {
  tlc "$1"
  case $2 in
    INVARIANTS) want=12 line="Error: Invariant $3 is violated." ;;
    PROPERTIES) want=13 line="Error: Action property $3 is violated." ;;
    TEMPORAL) want=13 line="Error: Temporal property $3 was violated." ;;
    *) die "unknown monitor kind: $2" ;;
  esac
  verdict=MISMATCH
  if [ "$code" -eq "$want" ] && [ "$distinct" -gt 0 ] && [ "$errors" -eq 1 ] \
    && grep -Fqx "$line" "$log"
  then verdict=ok; fi
  record "$want:$3" "$verdict"
}
pristine() {
  pass safety-good 105753
  pass safety-cross 129495
  pass live-good 12424
}

pristine
pass safety-neverRelease 159082
fail live-neverRelease TEMPORAL Recovers
fail live-offlineForever TEMPORAL Recovers
while read -r name kind monitor; do fail "mut-$name-$monitor" "$kind" "$monitor"; done < mutants.txt
fail wit-release PROPERTIES NeverReleased
fail wit-write INVARIANTS NeverWrittenAfterRecovery
fail wit-offlineOther INVARIANTS NeverIndependentOffline
pass late-good 80
fail late-rejectedSettles PROPERTIES RejectedKeepsOwed
pass older-good 194
fail older-rejectedSettles PROPERTIES RejectedKeepsOwed
pristine

sha -c inputs.sha256 > inputs.check || bad=$((bad + 1))
[ "$total" -eq 35 ] || bad=$((bad + 1))
if [ "$bad" -eq 0 ]; then verdict=PASS; else verdict=FAIL; fi
printf '%s runs=%s mismatches=%s\n' "$verdict" "$total" "$bad" | tee verdict.txt
sha verdict.txt results.tsv inputs.sha256 inputs.check logs/*.log > sealed.sha256
chmod a-w verdict.txt results.tsv inputs.sha256 inputs.check sealed.sha256 logs/*.log
[ "$verdict" = PASS ]
