import json, os, re, subprocess, sys, urllib.request, shutil

# 用法：python3 tools/motif_prompt_exp/run.py A_vague,B_struct,C_spec,D_through,E_spec_through 3
# 结果写到 $OUT（默认 /tmp/motif_prompt_exp）；omlx 端口与 key 运行时读 ~/.omlx/settings.json，不落盘。
HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
OUT = os.environ.get("OUT", "/tmp/motif_prompt_exp")
BIN = ROOT + "/target/debug/inkforge"
cfg = json.load(open(os.path.expanduser("~/.omlx/settings.json")))
KEY = cfg["auth"].get("api_key") or ""
BASE = "http://127.0.0.1:%d/v1" % cfg["server"].get("port", 8000)

def req(path, body=None):
    r = urllib.request.Request(BASE + path, data=json.dumps(body).encode() if body else None,
                               headers={"Content-Type": "application/json", **({"Authorization": "Bearer " + KEY} if KEY else {})})
    return json.load(urllib.request.urlopen(r, timeout=900))

models = [m["id"] for m in req("/models")["data"] if not re.search(r"embed|asr|tts", m["id"], re.I)]
MODEL = os.environ.get("MODEL") or models[0]
SYSTEM = subprocess.run([BIN, "prompt", "plan"], capture_output=True, text=True).stdout
STATE = "revision=0;layers=default;objects=[];motifs=[]"

INTENTS = {
 "A_vague": "画一个双峰骆驼的模板（define_motif，名字 骆驼），只定义模板，不用 compose。",
 "B_struct": open(HERE + "/intent_B.txt").read().strip(),
 "C_spec": open(HERE + "/intent_C.txt").read().strip(),
 "D_through": open(HERE + "/intent_D.txt").read().strip(),
 "E_spec_through": open(HERE + "/intent_E.txt").read().strip(),
}

def extract_motif(text):
    t = text.strip()
    t = re.sub(r"^```(json)?|```$", "", t, flags=re.M).strip()
    t = re.sub(r"<think>.*?</think>", "", t, flags=re.S).strip()
    i = t.find("{")
    b = json.loads(t[i:t.rfind("}") + 1])
    for c in b.get("commands", []):
        if c.get("op") == "define_motif":
            return c["motif"]
    raise ValueError("no define_motif")

variants = sys.argv[1].split(",") if len(sys.argv) > 1 else list(INTENTS)
runs = int(sys.argv[2]) if len(sys.argv) > 2 else 3
os.makedirs(OUT + "/empty", exist_ok=True)
summary = []
for v in variants:
    for k in range(runs):
        user = "当前场景：%s\n用户意图：%s\n只输出 JSON 命令批次。" % (STATE, INTENTS[v])
        out = req("/chat/completions", {"model": MODEL, "temperature": 0.6, "stream": False,
                  "messages": [{"role": "system", "content": SYSTEM}, {"role": "user", "content": user}]})
        text = out["choices"][0]["message"]["content"]
        d = OUT + "/%s_%d" % (v, k)
        shutil.rmtree(d, ignore_errors=True); os.makedirs(d)
        open(d + "/raw.txt", "w").write(text)
        try:
            m = extract_motif(text)
            m["name"] = "骆驼"; m["match"] = ["骆驼"]
            open(d + "/骆驼.json", "w").write(json.dumps(m, ensure_ascii=False, indent=1))
            env = dict(os.environ, INKFORGE_MOTIF_DIR=d, INKFORGE_PRESET_DIR=OUT + "/empty", INKFORGE_OUT=d, INKFORGE_MOTIF_SAVE="0")
            p = subprocess.run([BIN, "preview", "骆驼", "骆驼(pose=walk)", "--name", "pv"], capture_output=True, text=True, env=env, cwd="/tmp")
            notes = (p.stdout + p.stderr).strip().splitlines()[1:]
        except Exception as e:
            notes = ["FAIL: %s" % e]
        summary.append((v, k, notes))
        print(v, k, "|", " / ".join(notes)[:400] or "OK", flush=True)
json.dump(summary, open(OUT + "/summary_%s.json" % "_".join(variants), "w"), ensure_ascii=False, indent=1)
print("model:", MODEL)
