# 提交与 issue 挂载的机器约定（2026-12-01 加）

## 为什么加这条

SOP §1.5 / §2 要求「认领任务：在挂载 issue 下留一行」+「每条工作线挂一个 issue 编号」。
2026-12-01 那轮会话：**14 笔提交，0 次带 issue 号**。

根因同 `scripts/preflight.sh` 里记的那条：约定只写在文档里、没有任何机器检查，
就会被第一个具体技术问题挤到背景里。

## 约定（可检查）

**每笔改代码的提交**在消息**最末尾**带一行 trailer：

```
feat(rgx-kin): 一句话摘要

正文（可多段）……

Refs: #2
```

⚠ **trailer 必须在消息的最后一节**（后面不能再有正文段落）。
git 的 `%(trailers:...)` 只认末尾那一块；写在正文中间**不会被识别**
（2026-12-01 我自己先犯了这个错：把 `Refs: #2` 放在标题下、正文之前 ⇒
`git log --format='%(trailers:key=Refs)'` 返回空，检查形同虚设）。

- `#2` = rgx 的 FK/IK 判据挂载 issue（G3.1 的正文就在那儿）。
- 纯文档/清理提交可以不带；**改 `crates/` 的必须带**。
- 不写 `Closes`/`Fixes` —— 判据是分片闭合的，别用一次提交去关整个 issue。

## 怎么检查

```bash
# 本会话改了 crates/ 但没带 Refs 的提交
git log --oneline <base>..HEAD --format='%h %s%n%(trailers:key=Refs)' -- crates/ \
  | grep -B1 '^$' | head
```

或直接跑收尾自检（`scripts/preflight.sh --closing` 的第 ⑩ 项）。

## 与其他约定的关系

- SOP §6「提交信息：`type(scope): summary` + 要点列表」—— 本条是**追加**的 trailer 行，
  不改 `type(scope): summary` 格式。
- 署名/敏感词门（红线）不受影响。
