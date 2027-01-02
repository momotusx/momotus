/** Generates the Kotlin protocol DTOs from the ts-rs output the web family already uses
 * (apps/web/src/core/generated), so a protocol change shows up here as a stale file instead
 * of a runtime decode error. Run with `bun run dto`; a test fails when the committed Kotlin
 * is stale.
 *
 * ts-rs writes a small, regular TypeScript subset: object types, string literal unions,
 * unions of tagged objects, `Array<T>`, `T | null`, two-element tuples and one generic
 * (`ListDiff<T>`, written by hand in ListDiff.kt). ts-rs says `number` for every integer
 * and float, so the numeric kind comes from the field name below; an unknown numeric field
 * stops the generator instead of guessing. */

import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import ts from "typescript";

export const sourceDir = join(import.meta.dir, "../../web/src/core/generated");
export const outPath = join(import.meta.dir, "../core/src/main/kotlin/app/marquee/core/model/Generated.kt");

/** Hand-written in Kotlin: generic or tuple-carrying types the generator does not emit. */
const handWritten = new Set(["ListDiff"]);

const LONG = new Set([
  "resumeMs",
  "startBudgetEndsAt",
  "leftMs",
  "issuedAtMs",
  "expiresInMs",
  "revision",
  "sizeBytes",
  "maxSizeBytes",
  "addedMs",
  "clockGapMs",
  "rotationWaitMs",
  "expiresMs",
  "startMs",
  "endMs",
  "nextAtMs",
  "attempt",
  "sinceMs",
  "lastOkMs",
  // Accounts: a scheduled deletion, identity links (the relay's row id), a kit's last use.
  "dueMs",
  "createdMs",
  "link",
  "lastUsedMs",
  // M13 stream choice.
  "limitBytes",
  "atMs",
  "freeBytes",
  "sizeLimitBytes",
  // The streaming window's Buffer line.
  "budgetBytes",
  // The player's start progress (plans/player-polish.md 1.3).
  "haveBytes",
  "needBytes",
  // The size filter (plans/2026-12-18-subtitle-menu-versions-panel.md 2.4): its cap.
  "overBytes",
  "hideOverBytes",
  "bytesPerS",
  // Offline downloads (plans/offline-downloads.md 4.15).
  "bytesDone",
  "bytesTotal",
  "speedBps",
  "etaSecs",
  "downloadsBytes",
  "neededBytes",
  "bytes",
]);
// SubtitleTrack.ratio, SubtitleTiming.ratio: a frame-rate ratio (plans/2026-12-08-subtitle-auto-timing.md).
const FLOAT = new Set(["progress", "bitrateMbps", "needMbps", "haveMbps", "mbps", "madeForFps", "ratio"]);
/** Scalar fields the core added after the golden traces were recorded, as `Type.field`, with the
 * value the core uses when the key is absent. It must equal the core's serde default: kotlinx
 * leaves a field at its default out when encoding, and the core then fills in its own. */
const DEFAULTED = new Map([
  // Recorded Home traces from before the hero carousel and Top 10 rows (plans/appletv-polish.md H1, R1).
  ["Hero.rowId", "\"\""],
  // Recorded Home traces from before the hero's Play (plans/appletv-polish.md 18): no Play on its way.
  ["Hero.playPending", "false"],
  ["HomeRow.ranked", "false"],
  ["AddonsSnapshot.fresh", "false"],
  ["AddonInfo.builtIn", "false"],
  // Lists from installed addons (plans/plugins-and-marketplace.md 7.1): an older core cuts none.
  ["AddonList.more", "false"],
  ["SubtitleTrack.language", "\"\""],
  ["SubtitleTrack.languageName", "\"\""],
  ["SubtitleTrack.name", "\"\""],
  ["Prefs.defaultsSeen", "0"],
  // Discover v2 (plans/discover-v2.md section 4): an older core sends none of these.
  ["DiscoverSnapshot.genreLabel", "\"Genre\""],
  ["DiscoverSnapshot.scope", "Scope(services = 0, failed = 0, pending = 0)"],
  ["Prefs.discover", "DiscoverPrefs()"],
  // The Internet Archive source (plans/plugins-and-marketplace.md 4.4, 5): an older core sends
  // none of these, and its rows are all addon rows.
  ["Prefs.archive", "true"],
  ["Prefs.archiveNoticeSeen", "false"],
  // Zap (plans/zap.md 1.1): an older core and recorded traces send no dial; the core defaults to Near.
  ["Prefs.zapDial", "Dial.Near"],
  ["VersionRow.origin", "RowOrigin.Addon"],
  // The row holding the core's pick (owner, 2026-12-05): an older core marks none.
  ["VersionRow.pick", "false"],
  ["VersionsSnapshot.archive", "SourceRows(pending = false)"],
  // Nuvio plugins (4.4, 7.8): an older core runs none.
  ["VersionsSnapshot.plugins", "SourceRows(pending = false)"],
  ["PluginsAnswer.available", "false"],
  // plans/plugins-and-marketplace.md 4.1: a row from an older core plays as a direct link.
  ["VersionRow.kind", "SourceKind.Direct"],
  ["PlaybackSnapshot.retries", "0"],
  // Trakt for the whole Momotus account (plans/trakt-account.md): an older core sends neither.
  ["TraktStatus.shared", "false"],
  ["TraktStatus.dropStored", "false"],
  // plans/play-every-version.md 2e: an older core never offers another version mid-start.
  ["PlaybackSnapshot.chooseAnother", "false"],
  // Every start subtitle unreadable: an older core never says so.
  ["PlaybackSnapshot.startSubtitleFailed", "false"],
  // The playing file's audio description (core backlog C35): an older core never says so.
  ["PlaybackSnapshot.audioDescription", "false"],
  // A source reopened after a mid-play drop (plans/firetv-midplay-failure-2026-12-12.md 4.2): an older core never says so.
  ["PlaybackSnapshot.reopened", "false"],
  // Listening to the played audio for subtitle timing (decision 13 of the timing v2 plan): an older core never says so.
  ["PlaybackSnapshot.listen", "false"],
  // An older core reads no file for a sound track.
  ["PlaybackSnapshot.fileSound", "false"],
  // Dual subtitles (plans/dual-subtitles.md 3.1): an older core or recording has no second line.
  ["Prefs.subtitleLayout", "SubtitleLayout.Stacked"],
  ["Prefs.secondOnPause", "false"],
  // The player bar's subtitle style (plans/player-bar.md section 4): an older core or recording has neither.
  ["Prefs.subtitlePosition", "8"],
  ["Prefs.subtitleBackground", "SubtitleBackground.Box"],
  // Discover's preview Library state (core backlog C44b): an older core says nothing.
  ["ItemDetails.inLibrary", "false"],
  // Whether Add to Library can be offered (false on a kids profile): an older core always took it.
  ["TitleHeader.librarySettable", "true"],
  ["ItemDetails.librarySettable", "true"],
  ["SearchSnapshot.searchable", "0"],
  ["RankKey.pace", "3"],
  ["RankKey.covered", "0"],
  // The pick audit's tier, above resolution: an older core or recording ranks without it.
  ["RankKey.tier", "0"],
  // The original audio above a dub: an older core or recording never put a dub below, as when the original is not known.
  ["RankKey.original", "true"],
  ["MayPause.smallSwarm", "false"],
  ["Prefs.subtitleSize", "SubtitleSize.Medium"],
  // Accounts phase 1c: passkey kits and the devices that joined through one.
  ["MemberInfo.passkey", "false"],
  ["MemberInfo.viaPasskey", "false"],
  // Offline downloads: an older core never shows a title built from them.
  ["TitleHeader.offline", "false"],
  ["Devices.account", "\"\""],
  // The IMDb score: an older core or recording has no score to show.
  ["Tile.ratings", "Ratings()"],
  ["TitleDetails.ratings", "Ratings()"],
  // The title page's TMDB and Trakt slots and the genre chips' flag: an older core sends neither, so no slot and linked genres.
  ["TitleDetails.scores", "TitleScores(Slot.None, Slot.None)"],
  ["TitleHeader.genresLinked", "true"],
  ["TitleHeader.continuing", "false"],
  // The phone cover's printed title: an older core sends no cover, so nothing hangs on it.
  ["TitleDetails.coverTitled", "false"],
  // The subtitle picker (plans/player-polish.md 2): an older core names no language of its own and no fit.
  ["SubtitleTrack.nativeName", "\"\""],
  // The device's language in the pickers: an older core marks none.
  ["LanguageChoice.device", "false"],
  // The language picker (plans/onboarding-language-picker.md): an older core sends no own name and no sort key.
  ["LanguageChoice.native", "\"\""],
  ["LanguageChoice.sort", "\"\""],
  ["SubtitleTrack.fits", "false"],
  // The best-timed subtitle (plans/player-polish.md 2g): an older core marks no hash match.
  ["SubtitleTrack.hashMatch", "false"],
  // Its remembered delay: an older core remembers none.
  ["SubtitleTrack.delayMs", "0"],
  // Automatic timing (plans/2026-12-08-subtitle-auto-timing.md): an older core times nothing.
  ["SubtitleTrack.ratio", "1f"],
  ["SubtitleTrack.timing", "null"],
  // What Apple picks its player engine by (plans/apple-second-engine.md 2.1): an older core names none.
  ["PlaybackSnapshot.container", "null"],
  ["PlaybackSnapshot.audio", "emptyList()"],
  ["PlaybackSnapshot.engine", "null"],
  // The loading deck (plans/loading-deck-build.md): an older core shows none, and asks for no facts.
  ["PlaybackSnapshot.deck", "null"],
  ["Prefs.deckWhileLoading", "true"],
  // Incognito (plans/batch-10-incognito.md 2.8): an older core never reports an unread end.
  ["ProfilesSnapshot.incognitoEnded", "false"],
  // First run's profile step (plans/first-screens.md 4.2): absent reads as answered, so an older core never shows the form.
  ["ProfilesSnapshot.profileStepDone", "true"],
  // The subtitle look and the size filter (plans/2026-12-18-subtitle-menu-versions-panel.md 2.1, 2.4): an older core
  // or recording has neither.
  ["Prefs.subtitleLook", "SubtitleLook.Standard"],
  ["StreamPrefs.sizeChosen", "false"],
  ["StreamPrefs.hideLarger", "true"],
  ["VersionsSnapshot.showingLarger", "false"],
  ["VersionRow.section", "SectionQuality.Other"],
]);
const INT = new Set([
  // The loading deck (plans/loading-deck-build.md): a card's place and time, its map's box and outlines.
  "index",
  "dwellMs",
  "x",
  "y",
  "w",
  "h",
  "land",
  // Tile.rank: a Top 10 tile's place, 1 to 10.
  "rank",
  "overCount",
  // Discover v2: a list's scope (plans/discover-v2.md section 4).
  "services",
  "failed",
  "looked",
  // Offline downloads: counts (plans/offline-downloads.md 4.15).
  "running",
  "queued",
  "seasons",
  "episodes",
  "downloaded",
  "active",
  "downloads",
  "count",
  // Captions.languages: how many subtitle languages a video has (C34).
  "languages",
  "delayMs",
  "offsetMs",
  "retries",
  "searchable",
  "pace",
  "covered",
  "version",
  "defaultsSeen",
  "position",
  "max",
  "epoch",
  "pending",
  "series",
  "pushed",
  "stale",
  "refused",
  "waiting",
  "pulled",
  "applied",
  "unreadable",
  "newer",
  "parked",
  "oldEpochWrites",
  "season",
  "episode",
  "count",
  "seasons",
  "selectedSeason",
  "maxHeight",
  "seeds",
  "failoverCount",
  "titles",
  "inProgress",
  "watched",
  "addonsImported",
  "seriesUnmatched",
  "byReason[]",
  "pendingWrites",
  "unmapped",
  "done",
  "total",
  // M13 stream choice: the sort key, the reason lines, the speed and the learned counters.
  "start",
  "tier",
  "effectiveHeight",
  "within",
  "seeders",
  "year",
  "samples",
  "ready",
  "height",
  "hdr",
  "size",
  "picks",
  "screenClass",
  "runtimeMin",
  "minSeeders",
  "learnedEpoch",
  "aheadMin",
  // The player's start progress: peers, and the source of how many.
  "peers",
  "source",
  "sources",
  // The player bar's subtitle position, percent (plans/player-bar.md section 4).
  "subtitlePosition",
  // The size filter's hidden versions, by section and those a direct link plays.
  "uhd",
  "fhd",
  "hd",
  "other",
  "direct",
]);

type TypeIr =
  | { k: "string" }
  | { k: "boolean" }
  | { k: "number"; field: string }
  | { k: "array"; of: TypeIr }
  | { k: "nullable"; of: TypeIr }
  | { k: "tuple"; items: TypeIr[] }
  | { k: "ref"; name: string; args: TypeIr[] };

interface Field {
  name: string;
  type: TypeIr;
  doc: string | null;
}

interface Variant {
  tag: string;
  fields: Field[];
}

type Decl =
  | { name: string; doc: string | null; kind: "object"; fields: Field[] }
  | { name: string; doc: string | null; kind: "enum"; values: string[] }
  | { name: string; doc: string | null; kind: "tagged"; tagField: string; variants: Variant[] };

const pascal = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);
const unquote = (s: string) => s.replace(/^["']|["']$/g, "");

function docOf(node: ts.Node): string | null {
  const docs = (node as ts.Node & { jsDoc?: ts.JSDoc[] }).jsDoc;
  const text = docs?.map((d) => (typeof d.comment === "string" ? d.comment : "")).join("\n").trim();
  return text ? text : null;
}

function typeIr(node: ts.TypeNode, field: string): TypeIr {
  if (node.kind === ts.SyntaxKind.StringKeyword) return { k: "string" };
  if (node.kind === ts.SyntaxKind.BooleanKeyword) return { k: "boolean" };
  if (node.kind === ts.SyntaxKind.NumberKeyword) return { k: "number", field };
  // An opaque record the app keeps in its keystore and hands back verbatim (the Trakt record).
  if (node.kind === ts.SyntaxKind.UnknownKeyword) return { k: "nullable", of: { k: "ref", name: "KeystoreRecord", args: [] } };
  if (ts.isUnionTypeNode(node)) {
    const parts = node.types.filter((t) => !(ts.isLiteralTypeNode(t) && t.literal.kind === ts.SyntaxKind.NullKeyword));
    if (parts.length === node.types.length - 1 && parts.length === 1) {
      return { k: "nullable", of: typeIr(parts[0] as ts.TypeNode, field) };
    }
  }
  if (ts.isTupleTypeNode(node)) return { k: "tuple", items: node.elements.map((e) => typeIr(e, `${field}[]`)) };
  if (ts.isTypeReferenceNode(node)) {
    const name = node.typeName.getText();
    // The sync keystore record is opaque to the app: it stores it and hands it back (SyncRecord,
    // a JsonObject, in Sync.kt).
    if (name === "Record" && node.typeArguments?.length === 2) return { k: "ref", name: "SyncRecord", args: [] };
    const args = (node.typeArguments ?? []).map((t) => typeIr(t, field));
    if (name === "Array") return { k: "array", of: args[0] as TypeIr };
    return { k: "ref", name, args };
  }
  throw new Error(`unsupported type in ${field}: ${node.getText()}`);
}

function fieldsOf(literal: ts.TypeLiteralNode, skip?: string): Field[] {
  const out: Field[] = [];
  for (const member of literal.members) {
    if (!ts.isPropertySignature(member) || !member.type) throw new Error(`unsupported member: ${member.getText()}`);
    if (member.questionToken) throw new Error(`optional member: ${member.getText()} (ts-rs writes null, not ?:)`);
    const name = unquote(member.name.getText());
    if (name === skip) continue;
    out.push({ name, type: typeIr(member.type, name), doc: docOf(member) });
  }
  return out;
}

function isStringLiteral(t: ts.TypeNode): t is ts.LiteralTypeNode {
  return ts.isLiteralTypeNode(t) && ts.isStringLiteral(t.literal);
}

function taggedOf(name: string, members: ts.TypeLiteralNode[]): { tagField: string; variants: Variant[] } {
  // The tag is the property that is a string literal in every member.
  const first = members[0] as ts.TypeLiteralNode;
  const tagField = first.members
    .filter(ts.isPropertySignature)
    .map((m) => unquote(m.name.getText()))
    .find((candidate) =>
      members.every((m) =>
        m.members.some(
          (p) => ts.isPropertySignature(p) && unquote(p.name.getText()) === candidate && p.type && isStringLiteral(p.type),
        ),
      ),
    );
  if (!tagField) throw new Error(`${name}: no common tag property`);
  const variants = members.map((m) => {
    const tagMember = m.members.find((p) => ts.isPropertySignature(p) && unquote(p.name.getText()) === tagField);
    const tag = unquote(((tagMember as ts.PropertySignature).type as ts.LiteralTypeNode).literal.getText());
    return { tag, fields: fieldsOf(m, tagField) };
  });
  return { tagField, variants };
}

function declOf(statement: ts.TypeAliasDeclaration): Decl | null {
  const name = statement.name.text;
  if (handWritten.has(name)) return null;
  const doc = docOf(statement);
  const type = statement.type;
  if (ts.isTypeLiteralNode(type)) return { name, doc, kind: "object", fields: fieldsOf(type) };
  if (ts.isUnionTypeNode(type) && type.types.every(isStringLiteral)) {
    return { name, doc, kind: "enum", values: type.types.map((t) => unquote((t as ts.LiteralTypeNode).literal.getText())) };
  }
  if (ts.isUnionTypeNode(type) && type.types.every(ts.isTypeLiteralNode)) {
    return { name, doc, kind: "tagged", ...taggedOf(name, type.types as ts.TypeLiteralNode[]) };
  }
  // serde's flatten of a tagged enum into a struct: `{common} & ({tag: "a", ...} | ...)`. One class
  // with the tag as text and every variant's fields, null where the variant has none.
  if (ts.isIntersectionTypeNode(type) && type.types.length === 2) {
    const [common, rest] = type.types as [ts.TypeNode, ts.TypeNode];
    const union = ts.isParenthesizedTypeNode(rest) ? rest.type : rest;
    if (ts.isTypeLiteralNode(common) && ts.isUnionTypeNode(union) && union.types.every(ts.isTypeLiteralNode)) {
      const { tagField, variants } = taggedOf(name, union.types as ts.TypeLiteralNode[]);
      const fields: Field[] = [{ name: tagField, type: { k: "string" }, doc: null }];
      for (const f of variants.flatMap((v) => v.fields)) {
        const nullable: TypeIr = f.type.k === "nullable" ? f.type : { k: "nullable", of: f.type };
        const seen = fields.find((g) => g.name === f.name);
        if (seen && JSON.stringify(seen.type) !== JSON.stringify(nullable)) throw new Error(`${name}.${f.name}: variants disagree`);
        if (!seen) fields.push({ ...f, type: nullable });
      }
      return { name, doc, kind: "object", fields: [...fields, ...fieldsOf(common)] };
    }
  }
  throw new Error(`${name}: unsupported declaration`);
}

function numberType(field: string): string {
  if (LONG.has(field)) return "Long";
  if (FLOAT.has(field)) return "Float";
  if (INT.has(field)) return "Int";
  throw new Error(`numeric field '${field}' has no Kotlin type: add it to LONG, FLOAT or INT in scripts/dto.ts`);
}

function kotlinType(t: TypeIr): string {
  switch (t.k) {
    case "string":
      return "String";
    case "boolean":
      return "Boolean";
    case "number":
      return numberType(t.field);
    case "array":
      return `List<${kotlinType(t.of)}>`;
    case "nullable":
      return `${kotlinType(t.of)}?`;
    case "tuple":
      if (t.items.length !== 2) throw new Error("only two-element tuples are supported");
      return `Tuple2<${t.items.map(kotlinType).join(", ")}>`;
    case "ref":
      return t.args.length ? `${t.name}<${t.args.map(kotlinType).join(", ")}>` : t.name;
  }
}

const kdoc = (doc: string | null, indent: string) =>
  doc ? `${indent}/** ${doc.replace(/\s*\n\s*/g, " ")} */\n` : "";

function params(owner: string, fields: Field[], indent: string): string {
  return fields
    .map((f) => {
      const type = kotlinType(f.type);
      // A field the core leaves out (an older recording, a newer field) is null or empty.
      const defaulted = DEFAULTED.get(`${owner}.${f.name}`);
      const fallback = defaulted
        ? ` = ${defaulted}`
        : f.type.k === "nullable"
          ? " = null"
          : f.type.k === "array"
            ? " = emptyList()"
            : "";
      return `${kdoc(f.doc, indent)}${indent}val ${f.name}: ${type}${fallback},`;
    })
    .join("\n");
}

/** Tagged unions whose string fields are keys, tokens or secrets, printed as hidden: every
 * string field (`*`), or the named ones. A sign-in's error code and account id print, so a log
 * line still says what happened. */
const SECRET_FIELDS = new Map([
  ["DebridCredential", new Set(["*"])],
  ["SignInSnapshot", new Set(["url", "ticket", "receipt"])],
]);

const isRecord = (t: TypeIr): boolean =>
  (t.k === "ref" && (t.name === "SyncRecord" || t.name === "KeystoreRecord")) || (t.k === "nullable" && isRecord(t.of));

/**
 * A class that carries the keystore record gets a `toString` that never prints it (it holds keys
 * and a token), whatever logs or crash reports a value ends up in. Other fields print as usual.
 */
function redactingToString(className: string, fields: Field[], indent: string, secret = new Set<string>()): string | null {
  const hidden = (f: Field) => isRecord(f.type) || (f.type.k === "string" && (secret.has("*") || secret.has(f.name)));
  if (!fields.some(hidden)) return null;
  const parts = fields.map((f) => {
    if (!hidden(f)) return `${f.name}=$${f.name}`;
    return f.type.k === "nullable" ? `${f.name}=\${${f.name}?.let { "hidden" }}` : `${f.name}=hidden`;
  });
  return (
    `${indent}// Holds keys or a token: never printed.\n` +
    `${indent}override fun toString() = "${className}(${parts.join(", ")})"`
  );
}

function emit(d: Decl): string {
  switch (d.kind) {
    case "object": {
      const body = redactingToString(d.name, d.fields, "    ");
      return `${kdoc(d.doc, "")}@Serializable\ndata class ${d.name}(\n${params(d.name, d.fields, "    ")}\n)${body ? ` {\n${body}\n}` : ""}\n`;
    }
    case "enum": {
      // A value from a newer core reads as Unknown instead of failing the message (FallbackEnumSerializer.kt).
      // An enum with its own "unknown" falls back to that one instead of a second Unknown.
      const entries = d.values.map((v) => `    ${pascal(v)}("${v}"),`).join("\n");
      const own = d.values.some((v) => pascal(v) === "Unknown");
      const unknown = own ? "\n    ;" : "\n\n    /** A value from a newer core that this app does not know yet. */\n    Unknown(\"\"),\n    ;";
      const serializer = `    object Serializer : FallbackEnumSerializer<${d.name}>("${d.name}", ${d.name}.entries, ${d.name}::wire, Unknown)`;
      return `${kdoc(d.doc, "")}@Serializable(with = ${d.name}.Serializer::class)\nenum class ${d.name}(\n    val wire: String,\n) {\n${entries}${unknown}\n\n${serializer}\n}\n`;
    }
    case "tagged": {
      const body = d.variants
        .map((v) => {
          const cls = pascal(v.tag);
          if (v.fields.length === 0) {
            return `    @Serializable\n    @SerialName("${v.tag}")\n    data object ${cls} : ${d.name}`;
          }
          const body = redactingToString(cls, v.fields, "        ", SECRET_FIELDS.get(d.name));
          return `    @Serializable\n    @SerialName("${v.tag}")\n    data class ${cls}(\n${params(cls, v.fields, "        ")}\n    ) : ${d.name}${body ? ` {\n${body}\n    }` : ""}`;
        })
        .join("\n\n");
      return `${kdoc(d.doc, "")}@Serializable\n@JsonClassDiscriminator("${d.tagField}")\nsealed interface ${d.name} {\n${body}\n}\n`;
    }
  }
}

export function generate(dir: string): string {
  const decls: Decl[] = [];
  const unused = new Set(DEFAULTED.keys());
  for (const file of readdirSync(dir).filter((f) => f.endsWith(".ts")).sort()) {
    const source = ts.createSourceFile(file, readFileSync(join(dir, file), "utf8"), ts.ScriptTarget.ES2022, true);
    for (const statement of source.statements) {
      if (ts.isTypeAliasDeclaration(statement)) {
        const decl = declOf(statement);
        if (decl) decls.push(decl);
      }
    }
  }
  decls.sort((a, b) => a.name.localeCompare(b.name));
  for (const d of decls) {
    if (d.kind === "object") for (const f of d.fields) unused.delete(`${d.name}.${f.name}`);
    // A tagged variant's fields are named by the variant's class, as `params` reads them.
    if (d.kind === "tagged") for (const v of d.variants) for (const f of v.fields) unused.delete(`${pascal(v.tag)}.${f.name}`);
  }
  if (unused.size) throw new Error(`DEFAULTED names no field: ${[...unused].join(", ")}`);
  return [
    "// Generated by scripts/dto.ts from apps/web/src/core/generated (ts-rs). Do not edit.",
    "@file:OptIn(kotlinx.serialization.ExperimentalSerializationApi::class)",
    "",
    "package app.marquee.core.model",
    "",
    "import kotlinx.serialization.SerialName",
    "import kotlinx.serialization.Serializable",
    "import kotlinx.serialization.json.JsonClassDiscriminator",
    "",
    decls.map(emit).join("\n"),
  ].join("\n");
}

if (import.meta.main) {
  writeFileSync(outPath, generate(sourceDir));
  console.log(`wrote ${outPath}`);
}
