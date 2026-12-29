fails=0
check() { if "${@:2}"; then echo "PASS  $1"; else echo "FAIL  $1"; fails=$((fails+1)); fi; }
root=$(pwd); py=$(command -v python3 || command -v python)
bin=$root/cli/muunna-cli; [ -e "$bin.exe" ] && bin=$bin.exe
d=$(mktemp -d); cd "$d"
printf 'a\tb\n1\t2\n' > "été 1.tsv"; echo '{"a":[{"n":1}],"b":[{"n":2}]}' > deux.json; echo pas un pdf > faux.pdf
cp "$root/samples/photo.png" . 2>/dev/null; ls
sum() { cksum "été 1.tsv" deux.json faux.pdf; }; before=$(sum)
check "version" bash -c "'$bin' --version | grep -q 0.4.1"
"$bin" --jsonl --to csv -- "été 1.tsv" deux.json absent.tsv faux.pdf "été 1.tsv" > out.jsonl 2> err.txt; code=$?
cat out.jsonl err.txt; echo "code $code"
check "exit code 1 when one fails" [ $code = 1 ]
cat > look.py <<'P'
import json, os, sys
sys.stdout.reconfigure(encoding='utf-8')
r = sorted((json.loads(l) for l in open('out.jsonl', encoding='utf-8')), key=lambda x: x['index'])
assert [x['index'] for x in r] == [0, 1, 2, 3, 4], r
assert [x['status'] for x in r] == ['ok', 'ok', 'error', 'error', 'ok'], r
files = [f for x in r if x['status'] == 'ok' for f in x['files']]
assert len(files) == len(set(files)) == 4 and all(os.path.isfile(f) for f in files), files
P
check "a line for each file, every result named" "$py" look.py
check "the originals are intact" [ "$before" = "$(sum)" ]
"$bin" formats --jsonl > all.jsonl; check "formats as lines" [ $? = 0 ]
"$bin" formats nimporte --jsonl; check "unknown format gives 2" [ $? = 2 ]
"$bin" "été 1.tsv" --to csv; check "text output as before" [ $? = 0 ]
if [ "$(uname)" = Darwin ]; then "$bin" --jsonl --to csv -- deux.json | head -c 0; else "$bin" --jsonl --to csv -- deux.json > /dev/null; fi
cd "$root"; "$py" packaging/cli.py; check "a second archive never replaces the first" [ $? != 0 ]
echo "$fails failed"; exit $fails
