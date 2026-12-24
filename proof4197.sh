set -euo pipefail
base=0cdd05c018baa40b1c544ab4183f123598c8833b
candidate=$(git rev-parse HEAD^)
git diff --name-only "$base" "$candidate"
test "$(git rev-parse "$candidate^")" = "$base"
git restore --source="$base" -- crates/engine crates/pipeline
mkdir -p crates/engine/examples proof
cp proof4197.rs crates/engine/examples/proof4197.rs
cargo run --locked -p lightcraft-engine --example proof4197
# Read the live access tree alongside headless screenshots. Identical instrumentation in both builds.
sed -i 's/^egui = { workspace = true }/egui = { workspace = true, features = ["accesskit"] }/' crates/ui-egui/Cargo.toml
/usr/bin/python3 - <<'PY'
from pathlib import Path
f = Path('crates/ui-egui/src/headless.rs')
s = f.read_text().replace("let mut out = self.ctx.run_ui(raw, run_ui);", """
        self.ctx.enable_accesskit();
        let mut out = self.ctx.run_ui(raw, run_ui);
        if let (Ok(path), Some(tree)) = (std::env::var("PROOF_TREE"), &out.platform_output.accesskit_update) {
            std::fs::write(path,format!("{tree:#?}")).unwrap();
        }
""")
f.write_text(s)
PY
cat > proof/tour.jsonl <<'EOF'
{"method":"ui.set","params":{"view":"detail","right":"edit","openSections":["light"]}}
{"method":"ui.settle","params":{"timeoutMs":40000}}
{"method":"ui.inspect"}
{"method":"ui.screenshot"}
EOF
for stage in before after; do
  if [ "$stage" = after ]; then
    git restore --source="$candidate" -- crates/engine crates/pipeline
    git diff --exit-code "$candidate" -- crates/engine crates/pipeline
  fi
  cargo build --locked -p lightcraft-cli --no-default-features
  cli=target/debug/lightcraft-cli
  for scene in lake dunes field canyon coast; do
    f=proof/$scene
    LIGHTCRAFT_PROFILE=1 "$cli" render "$f.dng" -o "$f-$stage.png" 2>"$f-$stage.log"
    grep -i DNGTONE "$f-$stage.log" || true
    "$cli" render "$f-control.dng" -o "$f-control-$stage.png"
    PROOF_TREE="$f-$stage-tree.txt" "$cli" snapshot "$f.dng" --size 1440x960 --script proof/tour.jsonl -o "$f-$stage-ui.png" >"$f-$stage.jsonl"
    grep -i -m 1 'exposure' "$f-$stage-tree.txt"
  done
done
/usr/bin/python3 - <<'PY'
import json
from pathlib import Path
from PIL import Image, ImageChops, ImageStat
def img(k):return Image.open('proof/'+k+'.png').convert('RGB')
def error(a,b):return sum(ImageStat.Stat(ImageChops.difference(a,b)).mean)/3
results={}
for key in ['lake','dunes','field','canyon','coast']:
    orig,new,ref=[img(key+'-'+i) for i in ['before','after','reference']]
    results[key]=[error(orig,ref),error(new,ref),error(img(key+'-control-before'),img(key+'-control-after'))]
    print(key,results[key])
Path('proof/errors.json').write_text(json.dumps(results))
assert all(after<before and control==0 for before,after,control in results.values())
PY
