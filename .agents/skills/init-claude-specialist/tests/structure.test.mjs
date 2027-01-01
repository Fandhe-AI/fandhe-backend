// init-claude-specialist の構造回帰テスト。
// CI の skill-tests ジョブ（.github/workflows/ci.yml）は
// `skills/*/tests/**/*.test.mjs` を failglob 前提で探すため、このリポジトリに
// 1 本もテストが無いとグロブ展開自体が失敗してジョブが落ちる。sample-skill 撤去後の
// 唯一のスキルである init-claude-specialist に、SKILL.md と sample/ 雛形の
// 構成崩れ（frontmatter 欠落・雛形ファイル消失・既定値記述の欠落）を検出する
// 回帰テストとして配置する。
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";

const skillDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const skillMdPath = path.join(skillDir, "SKILL.md");
const skillMd = readFileSync(skillMdPath, "utf8");

// SKILL.md の frontmatter（1 個目と 2 個目の `---` の間）のみを取り出す。
// 本文側に同名の語（例: 見出しの「model」）が出ても frontmatter 検証に混ざらないようにする。
function extractFrontmatter(md) {
  const lines = md.split("\n");
  assert.equal(lines[0], "---", "1 行目が '---' で始まっていない");
  const end = lines.indexOf("---", 1);
  assert.notEqual(end, -1, "frontmatter を閉じる '---' が見つからない");
  return lines.slice(1, end).join("\n");
}

// 雛形ファイル（sample/specialist-agent-template.md）は説明文の後に
// ```markdown フェンスで agent 本体（frontmatter 込み）を埋め込む構成。
// フェンス内のみを対象にしないと、説明文中の語句が frontmatter 検証に混ざる。
// ブロックが増えても tools 逸脱を見落とさないよう、全ブロックを列挙して返す。
function extractAllMarkdownFences(md) {
  const matches = [...md.matchAll(/```markdown\n([\s\S]*?)\n```/g)].map((m) => m[1]);
  assert.ok(matches.length > 0, "```markdown コードフェンスが見つからない");
  return matches;
}

// frontmatter の `tools:` フィールドの値を、ブロックリスト形式
// (`tools:\n  - Read\n  - Bash`) とフロー形式 (`tools: [Read, Bash]`) の
// 両方に対応して抽出し、Set で返す。行頭の `- ` グレップ単独では
// フロー形式や tools 以外の箇所（本文の箇条書き等）を見落とす／誤検出するため、
// 必ず `tools:` 行を起点にどちらの表記かを判定してから走査する。
function parseListField(fm, field) {
  const lines = fm.split("\n");
  const idx = lines.findIndex((line) => new RegExp(`^${field}:`).test(line));
  assert.notEqual(idx, -1, `frontmatter に '${field}:' が無い`);

  const stripInlineCommentAndQuotes = (s) =>
    s
      .replace(/#.*$/, "") // YAML インラインコメント（`# ...`）を除去
      .trim()
      .replace(/^["']|["']$/g, ""); // 前後の引用符を除去

  const indent = lines[idx].match(/^(\s*)/)[1].length;
  const inlineValue = lines[idx].replace(new RegExp(`^${field}:\\s*`), "").trim();
  let rawItems;
  if (inlineValue.startsWith("[")) {
    // フロー形式: `field: [A, B, ...]`
    const flowMatch = inlineValue.match(/^\[([\s\S]*?)\]/);
    assert.ok(flowMatch, `${field} のフロー形式が閉じていない: ${inlineValue}`);
    rawItems = flowMatch[1].split(",");
  } else {
    // ブロック形式: 次行以降の `- ` 始まり行を収集する。ただし起点の行より
    // 深い字下げの項目のみを受理する（同列以下の字下げは配下ではない
    // 無効 YAML であり、誤って有効な項目として素通りさせない）。
    rawItems = [];
    for (let i = idx + 1; i < lines.length; i += 1) {
      if (/^\s*(#.*)?$/.test(lines[i])) continue;
      const itemMatch = lines[i].match(/^(\s*)-\s+(.+)$/);
      if (!itemMatch || itemMatch[1].length <= indent) break;
      rawItems.push(itemMatch[2]);
    }
  }

  const cleaned = rawItems.map(stripInlineCommentAndQuotes).filter((s) => s.length > 0);
  assert.ok(cleaned.length > 0, `${field} フィールドから値を抽出できなかった`);
  return cleaned;
}

function parseToolsSet(fm) {
  return new Set(parseListField(fm, "tools"));
}

test("SKILL.md の frontmatter に name / description / user-invocable が揃っている", () => {
  const fm = extractFrontmatter(skillMd);
  assert.match(fm, /^name:\s*init-claude-specialist\s*$/m);
  assert.match(fm, /^description:/m);
  assert.match(fm, /^user-invocable:\s*true\s*$/m);
});

test("SKILL.md 本文が既定 model/effort（sonnet / low）に言及している", () => {
  // Step 3 のフィールド表・「注意事項」節の記述。既定値が変わった場合はここも
  // 追随させる必要があるため、具体的な語で固定する。
  assert.match(skillMd, /既定\s*`sonnet`/);
  assert.match(skillMd, /既定\s*`low`/);
});

const sampleFiles = [
  "sample/specialist-agent-template.md",
  "sample/specialist-delegation-template.md",
  "sample/specialist-skill-example.md",
];

for (const rel of sampleFiles) {
  test(`sample 雛形が存在する: ${rel}`, () => {
    assert.ok(existsSync(path.join(skillDir, rel)), `${rel} が見つからない`);
  });
}

test("specialist-agent-template.md に agent frontmatter の必須フィールドが揃っている", () => {
  const tpl = readFileSync(path.join(skillDir, "sample/specialist-agent-template.md"), "utf8");
  const fences = extractAllMarkdownFences(tpl);

  // name/description/model/effort のプレースホルダ検証は基本形（1 個目のブロック）のみを
  // 対象とする。
  const fm = extractFrontmatter(fences[0]);
  assert.match(fm, /^name:\s*\{\{name\}\}\s*$/m);
  assert.match(
    fm,
    /^description:\s*".*\{\{skill_description_summary\}\}.*\{\{trigger_phrases\}\}.*"\s*$/m,
  );
  assert.match(fm, /^model:\s*\{\{specialist_model_or_default_sonnet\}\}\s*$/m);
  assert.match(fm, /^effort:\s*\{\{specialist_effort_or_default_low\}\}\s*$/m);

  // 相談用途の読み取り専用 agent を作る設計のため、tools は許可リストの完全一致のみ許容する
  // （init-claude-specialist SKILL.md「注意事項」節・agent-authoring.md の最小権限方針）。
  // ブロック形式の `- Bash` 単独行グレップでは `tools: [Read, Bash]` のようなフロー形式や
  // 許可ツールへの誤字混入（例: `Read2`）を見落とすため、フィールド値全体を集合として
  // 抽出し、許可リストとの集合一致（過不足なし）で検証する。この検証は基本形ブロックに
  // 限らず、全 agent ブロックに適用する。
  // tools フィールド省略のブロックを skip すると、省略時に Claude Code が全ツール
  // （Edit / Write / Bash 含む）を既定付与するため検査が素通りになる。雛形内の
  // markdown フェンスは全て agent 定義なので、tools の存在自体も必須として検証する
  // （欠落は parseToolsSet 内の assert が検出する）。
  const allowedTools = new Set(["Read", "Glob", "Grep", "WebFetch", "WebSearch"]);
  for (const [index, fence] of fences.entries()) {
    const blockFm = extractFrontmatter(fence);
    const actualTools = parseToolsSet(blockFm);
    assert.equal(
      actualTools.size,
      allowedTools.size,
      `ブロック ${index} の tools の件数が許可リストと不一致: [${[...actualTools].join(", ")}]`,
    );
    for (const tool of allowedTools) {
      assert.ok(actualTools.has(tool), `ブロック ${index} の tools に必須ツール ${tool} が含まれていない`);
    }
    for (const tool of actualTools) {
      assert.ok(allowedTools.has(tool), `ブロック ${index} の tools に許可外のツール ${tool} が含まれている`);
    }
  }
});

test("specialist-skill-example.md の見本 frontmatter が specialist 規約に沿っている", () => {
  const example = readFileSync(path.join(skillDir, "sample/specialist-skill-example.md"), "utf8");
  assert.match(example, /^specialist:\s*true\s*$/m);
  assert.match(example, /^specialist-model:/m);
  assert.match(example, /^specialist-effort:/m);
});

test("specialist-delegation-template.md が委譲先マッピング表とプレースホルダを含む", () => {
  const delegation = readFileSync(
    path.join(skillDir, "sample/specialist-delegation-template.md"),
    "utf8",
  );
  assert.match(delegation, /subagent_type/);
  assert.match(delegation, /\{\{name\}\}/);
});

// tools に Skill を足すと、対応 skill 以外も読み込める経路が開く。そのため対応 skill は
// frontmatter の skills で起動時に読み込ませる。skills が置換変数とずれると、生成した
// agent が別の skill を読む／何も読まないため、ブロックごとに完全一致で固定する。
test("specialist-agent-template.md の各ブロックの skills が対応する置換変数と一致する", () => {
  const tpl = readFileSync(path.join(skillDir, "sample/specialist-agent-template.md"), "utf8");
  const fences = extractAllMarkdownFences(tpl);
  const expected = [["{{name}}"]];
  assert.equal(fences.length, expected.length, "雛形のブロック数が想定と異なる");
  for (const [index, fence] of fences.entries()) {
    const actual = parseListField(extractFrontmatter(fence), "skills");
    assert.deepStrictEqual([...actual].sort(), [...expected[index]].sort(), `ブロック ${index} の skills が不一致（重複を含む）`);
    // skills の項目が tools に混ざらないこと（字下げ判定の回帰）
    assert.ok(!parseToolsSet(extractFrontmatter(fence)).has(expected[index][0]));
  }
});

// 本文に Skill ツールでの読み込み手順が戻ると、tools に Skill が無い agent が
// 実行不能な指示を持つ（#419 の不具合）。語の不在で固定する。
test("雛形の本文と SKILL.md に Skill ツールで読み込む手順が無い", () => {
  const tpl = readFileSync(path.join(skillDir, "sample/specialist-agent-template.md"), "utf8");
  for (const [index, fence] of extractAllMarkdownFences(tpl).entries()) {
    const lines = fence.split("\n");
    const body = lines.slice(lines.indexOf("---", 1) + 1).join("\n");
    assert.doesNotMatch(body, /Skill\s*ツール|Skill tool/i, `ブロック ${index} の本文に Skill ツールの語がある`);
  }
  assert.doesNotMatch(skillMd, /Skill ツールで/);
});

// skill の本文が読み込まれていない agent が一般論で答えると、専門家ペルソナの前提が崩れる。
// 雛形のブロックの手順に、読み込まれていないときに止める項目があることを固定する。
test("雛形の手順に skill 本文が未読み込みのとき止める項目がある", () => {
  const tpl = readFileSync(path.join(skillDir, "sample/specialist-agent-template.md"), "utf8");
  const fences = extractAllMarkdownFences(tpl);
  assert.equal(fences.length, 1, "雛形のブロック数が想定と異なる");
  for (const [index, fence] of fences.entries()) {
    const lines = fence.split("\n");
    const body = lines.slice(lines.indexOf("---", 1) + 1).join("\n");
    assert.match(body, /読み込まれていない場合は、一般論で回答しない/, `ブロック ${index} に止める項目が無い`);
    assert.match(body, /teammate.*sub-agent として起動し直す/, `ブロック ${index} に teammate の案内が無い`);
    assert.match(body, /init-claude-specialist.*再実行/, `ブロック ${index} に再実行の案内が無い`);
  }
});

// SKILL.md の Step 3 の表と雛形がずれると、生成手順が表の値で agent を作るため
// 編集系ツールや Skill が混入しうる。表側も同じ許可リストで検査する。
test("SKILL.md Step 3 の表の tools / skills が契約に沿っている", () => {
  const toolsRow = skillMd.match(/^\| `tools` \| `([^`]+)`/m);
  assert.ok(toolsRow, "表に tools の行が無い");
  const tools = new Set(toolsRow[1].split(",").map((t) => t.trim()));
  assert.deepEqual([...tools].sort(), ["Glob", "Grep", "Read", "WebFetch", "WebSearch"]);
  const skillsRow = skillMd.match(/^\| `skills` \| `<name>`/m);
  assert.ok(skillsRow, "表に skills の行（<name>）が無い");
});
