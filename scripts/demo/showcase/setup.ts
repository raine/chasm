// Sets up the showcase in an empty fixture: three invented projects, the fake
// agents' scripts, a fake gh, past sessions for History and terminals with
// scripted output. Then it starts chasmd and plays each session's turns with
// the demo clock set to when they happened.
//
// Sessions whose turns are over are recorded runs: their fake agent plays its
// turns and exits, as an agent chasm stopped would leave them. Only the
// sessions a scene shows waiting or working keep a fake agent running. The
// streaming one stops at the same point every time until `play` exists in the
// fake directory.
//
// Everything is written from fixed content, so two fixtures differ only in
// their paths.
import { appendFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { env } from "../env";
import { die } from "../output";
import { ctl, homeConfig, newSession, setClock, waitExit, waitFor, write, writeRecord, type Stage } from "../setup";
import { pause } from "../signals";
import { asciiJson, basename } from "../text";
import {
  deaf, FIFO_PROMPT, GPS_PROMPT, gpsNoise, motionFifo, PASSKEY_PROMPT, passkeys, RATE_LIMIT_PROMPTS, rateLimits,
  SLEEP_PROMPT, sleepCurrent,
} from "./claude-sessions";
import { github } from "./gh";
import { pastSessions } from "./past";
import { agy, anyCodex, codex, pi } from "./recordings";
import { INVOICE_UNPUSHED, repositories } from "./repositories";
import { terminals } from "./terminals";

const MIN = 60_000;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;

const HARNESSES = ["claude", "codex", "pi", "agy"] as const;
type Harness = (typeof HARNESSES)[number];

/** The time a frozen demo shows. A live one's times are relative to now. */
const FROZEN_AT = Date.UTC(2026, 10, 18, 15, 42);

/** Adds a Personal profile owning ~/code, shown on startup, and an empty
 * Work profile, so the sidebar shows its row of profiles. Every harness
 * directory exists, as a configured profile needs. */
function profiles(home: string): void {
  for (const dir of [".claude", ".codex", ".pi/agent", "work/.claude", "work/.codex", "work/.pi"]) {
    mkdirSync(`${home}/${dir}`, { recursive: true });
  }
  appendFileSync(`${home}/.config/chasm/config.yaml`, `profiles:
  personal:
    roots: [~/code]
    default: true
  work:
    roots: [~/work]
    claude_dir: ~/work/.claude
    codex_dir: ~/work/.codex
    pi_dir: ~/work/.pi
`);
}

/** Signs the Personal profile in to Claude and Codex as an invented account,
 * which the usage meters' tooltips name. */
function accounts(home: string): void {
  const email = "sam.rivera@example.com";
  const file = `${home}/.claude.json`;
  const config = existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) as object : {};
  const oauthAccount = { accountUuid: "demo", emailAddress: email, planDisplayName: "Max" };
  writeFileSync(file, asciiJson({ ...config, oauthAccount }));
  const part = (value: unknown) => Buffer.from(asciiJson(value)).toString("base64url");
  const claims = { email, "https://api.openai.com/auth": { chatgpt_plan_type: "plus" } };
  const token = `${part({ alg: "none" })}.${part(claims)}.demo`;
  writeFileSync(`${home}/.codex/auth.json`, asciiJson({
    auth_mode: "chatgpt", tokens: { id_token: token, access_token: "demo", refresh_token: "demo" },
  }));
}

/** Sets the showcase up in `fixture`, whose programs get this process's
 * environment, and writes demo.env last. */
export async function setUp(fixture: string, clock: "frozen" | "live"): Promise<void> {
  const stage: Stage = { fixture, env };
  const home = `${fixture}/home`;
  const now = clock === "frozen" ? FROZEN_AT : Math.floor(Date.now() / MIN) * MIN;
  const fake = (harness: Harness) => `${fixture}/fake/${harness}`;
  for (const harness of HARNESSES) mkdirSync(fake(harness), { recursive: true });
  await setClock(stage, now - 90 * DAY);
  await homeConfig(stage, readFileSync(join(import.meta.dir, "shell"), "utf8"));
  profiles(home);
  accounts(home);
  terminals(home);
  const { yard, buoy, trail, worktrees } = await repositories(stage, now);
  const repos = [yard, buoy, trail];
  await github(stage, Object.fromEntries(repos.map((path) => [`fernhill/${basename(path)}`, path])), INVOICE_UNPUSHED, now);
  pastSessions(home, new Map([...repos, ...Object.values(worktrees)].map((path) => [basename(path), path])), now);
  for (const harness of HARNESSES) {
    write(
      `${fixture}/agents/${harness}`,
      `#!/bin/sh\nFAKE_${harness.toUpperCase()}_DIR='${fake(harness)}' exec '${fixture}/bin/fake-${harness}' "$@"\n`,
      0o755,
    );
  }

  await setClock(stage, now - 7 * DAY);
  await ctl(stage, "start");
  for (const repo of repos) await ctl(stage, "project", "add", repo);

  /** How many processes of each fake have been started. */
  const started = { claude: 0, codex: 0, pi: 0, agy: 0 };

  /** Starts a session in `cwd` that plays `script`, and sends it `prompts`,
   * each `ago` before now. Returns its id. */
  async function play(
    cwd: string, harness: Harness, script: string, ...prompts: { ago: number; text: string }[]
  ): Promise<string> {
    write(`${fake(harness)}/script-${started[harness]++}`, script);
    const session = await newSession(stage, cwd, harness);
    for (const [i, { ago, text }] of prompts.entries()) {
      await setClock(stage, now - ago);
      const mark = `${fake(harness)}/turn-${i + 1}`;
      // Another session's script may have left a marker of that name.
      rmSync(mark, { force: true });
      await ctl(stage, "act", "send", session, text);
      if (harness === "claude" && i + 1 < prompts.length) await waitFor(mark, `turn ${i + 1} in ${cwd}`);
    }
    return session;
  }

  /** The same for a session that is over: waits until its fake has exited. */
  async function record(what: string, ...session: Parameters<typeof play>): Promise<string> {
    const id = await play(...session);
    const harness = session[1];
    await waitExit(fake(harness), started[harness] - 1, what);
    return id;
  }

  /** Waits until `session` waits on the user. */
  async function blocked(session: string, what: string): Promise<void> {
    const end = Date.now() + 30_000;
    while (!(await ctl(stage, "peek", session)).includes('"reason"')) {
      if (Date.now() > end) die(`${what} isn't waiting`);
      await pause(100);
    }
  }

  const { huts, fifo, vite, gps, packets, invoice, passkey } = worktrees;
  // Chats started or continued by hand answer whatever they are told.
  write(`${fake("claude")}/script-default`, "### respond\n");
  // For whoever copies it to script-N, for the Nth process.
  write(`${fake("claude")}/script-deaf`, deaf(invoice));
  write(`${fake("codex")}/script-default`, anyCodex(home, invoice));

  // Over: recorded runs, oldest first.
  const hutsPrompt = "Mark the huts that stay open in winter";
  await record("the winter huts session", huts, "pi", pi(home, huts, {
    title: "winter-huts",
    prompt: hutsPrompt,
    commands: [
      { command: "make tiles REGION=north", output: "north: 63 huts, 1284 tiles\nwrote build/north in 41 s\n" },
    ],
    final: "Huts that stay open now have a **snowflake** beside their symbol. " +
      "In the north that is 18 of 63, and the tiles are no larger.",
  }), { ago: 6 * DAY, text: hutsPrompt });
  const snoozed = await record(
    "the fifo session", fifo, "claude", motionFifo(fifo), { ago: 2 * DAY, text: FIFO_PROMPT },
  );
  const vitePrompt = "Upgrade Vite to 7.2 and make sure the build still works";
  await record("the vite session", vite, "pi", pi(home, vite, {
    title: "upgrade-vite",
    prompt: vitePrompt,
    commands: [
      { command: "npm install vite@^7.2.4", output: "added 3 packages, changed 11 packages in 4s\n" },
      {
        command: "npm run build",
        output: "vite v7.2.4 building for production...\n✓ 412 modules transformed.\ndist/index.html  0.62 kB\n" +
          "dist/assets/index-4f2a9c.js  186.40 kB │ gzip: 59.12 kB\n✓ built in 2.31s\n",
      },
    ],
    final: "Upgraded to **Vite 7.2.4**. The build passes with no config changes and the bundle is 3 KB smaller.",
  }), { ago: DAY + 3 * HOUR, text: vitePrompt });
  const edgesPrompt = "Find and fix the gaps at the tile edges";
  await record("the trail-tiles session", trail, "codex", codex(home, trail, {
    prompt: edgesPrompt,
    intro: "I'll build one region and compare neighbouring tiles.",
    command: "make check",
    ran: {
      output: "1284 tiles, 5012 shared edges\n37 edges differ, all where a path crosses them\n",
      final: "Paths now meet at the tile edges. Each tile was drawn without looking at its neighbours, so a path's " +
        "outline stopped at the edge.\n\n- `render` draws a **16 px buffer** around the tile and crops it\n" +
        "- `make check` now finds 0 differing edges out of 5,012",
    },
  }), { ago: 4 * HOUR, text: edgesPrompt });
  const rewind = await record(
    "the yard-portal session", yard, "claude", rateLimits(yard, now),
    { ago: 3 * HOUR, text: RATE_LIMIT_PROMPTS[0] }, { ago: 2 * HOUR + 40 * MIN, text: RATE_LIMIT_PROMPTS[1] },
  );
  const failed = await record(
    "the buoy-fw session", buoy, "claude", sleepCurrent(buoy), { ago: 55 * MIN, text: SLEEP_PROMPT },
  );
  const diff = await record("the gps session", gps, "claude", gpsNoise(gps), { ago: 25 * MIN, text: GPS_PROMPT });

  // Live: waiting on the user, or working.
  const packetsPrompt = "Pack each reading into a smaller radio packet, so the buoy can report every ten minutes.";
  const question = await play(packets, "agy", agy(
    packetsPrompt, "A few choices shape the packet, and the shore station depends on it, so I'd rather ask first.", [
      { question: "How should a packet be encoded?", options: ["Fixed layout", "CBOR"] },
      {
        question: "Which readings should every packet carry?", many: true,
        options: ["Wave height", "Wave period", "Water temperature", "Battery"],
      },
      {
        question: "What should happen to a packet no one acknowledges?", options: ["Send it with the next", "Drop it"],
      },
    ],
  ), { ago: 9 * MIN, text: packetsPrompt });
  await blocked(question, "the question");
  const invoicePrompt = "Invoice totals are off by a cent sometimes. Round to whole cents and add tests.";
  const approval = await play(invoice, "codex", codex(home, invoice, {
    prompt: invoicePrompt,
    intro: "I'll round each line and the total to whole cents, then run the billing tests.",
    command: "npm test -- billing",
    ran: {
      output: "✓ src/billing/invoice.test.ts (2 tests) 4ms\n\nTest Files  1 passed (1)\n     Tests  2 passed (2)\n",
      final: "Each line and the total are rounded to whole cents now, half away from zero, and the billing tests pass.",
    },
    asks: true,
  }), { ago: 4 * MIN, text: invoicePrompt });
  await blocked(approval, "the approval");
  const stream = await play(passkey, "claude", passkeys(passkey), { ago: 2 * MIN, text: PASSKEY_PROMPT });
  await waitFor(`${fake("claude")}/streaming`, "the streaming reply");

  await setClock(stage, now - MIN);
  await ctl(stage, "act", "snooze", snoozed, "--until-needed");
  await ctl(stage, "act", "create-shell", gps);
  await ctl(stage, "act", "create-shell", passkey);
  await pause(1000);
  await setClock(stage, now);

  const sessions = { snoozed, rewind, failed, diff, question, approval, stream };
  if (clock === "live") rmSync(`${fixture}/clock`);
  writeRecord(fixture, [
    `channel=${env.CHASM_CHANNEL}`,
    "scenario=showcase",
    ...Object.entries(sessions).map(([name, id]) => `session_${name}=${id}`),
    ...Object.entries(worktrees).map(([name, path]) => `worktree_${name}=${path}`),
    ...repos.map((path) => `repo_${basename(path).replaceAll("-", "_")}=${path}`),
  ]);
}
