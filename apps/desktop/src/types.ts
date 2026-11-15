/** The minimal shape a grid tile needs (album views only have ids). */
export interface TilePhoto {
  id: number;
  file_path?: string;
  width?: number | null;
  height?: number | null;
  group?: string | null;
  /** Frames in this photo's burst, counted by the library, not by the page. */
  group_size?: number;
  /** True on the frame the library would keep out of that burst. */
  group_best?: boolean;
}

/** A photo summary as returned by search/timeline. */
export interface PhotoSummary extends TilePhoto {
  file_path: string;
  taken_at: number | null;
  imported_at: number;
  width: number | null;
  height: number | null;
  mime: string;
  sensitivity_tier: string;
  /** Which vault it is in — only ever set while that vault is open. */
  vault?: number | null;
  group: string | null;
  group_size?: number;
  group_best?: boolean;
}

/** Something the library knows it has photos of: a pole, a place, a person. */
export interface Entity {
  id: number;
  kind: 'person' | 'pet' | 'vehicle' | 'place' | 'object' | 'org';
  label: string;
  /** How many photos of it the owner can see — the vault is not counted. */
  photos: number;
  /** When it was last photographed; absent on the detail endpoint. */
  last_seen?: number | null;
  /** Where it was when it was last photographed, if that photo knew. */
  place?: string | null;
}

/** A page of the timeline, with the cursor for the next one. */
export interface TimelinePage {
  photos: PhotoSummary[];
  next: { before_ts: number; before_id: number } | null;
  total: number;
}

/** What the library is still waiting on, pass by pass. */
/** What is doing a pass's work, and whether it is only a stand-in. */
export interface ProviderInfo {
  name: string;
  stand_in: boolean;
}

export interface EnrichmentStatus {
  pending: {
    embedding: number;
    text: number;
    appearance: number;
    objects: number;
    faces: number;
    captions: number;
  };
  total_pending: number;
  /** Which model backs each pass — `faces` is null when faces are off. */
  providers: {
    embedding: ProviderInfo;
    text: ProviderInfo;
    appearance: ProviderInfo;
    objects: ProviderInfo;
    captions: ProviderInfo;
    faces: ProviderInfo | null;
  };
  /** In the library, but this build cannot read their pixels. */
  unreadable: number;
}

/** A file the library holds but this build's decoder could not read. */
export interface UnreadableFile {
  photo_id: number;
  file_path: string;
  reason: string;
  decoder_version: number;
  failed_at: number;
}

export interface Overview {
  photos: number;
  albums: number;
  entities: number;
  events: number;
  kinds: KindCount[];
}

/** How many photos are of each kind (photograph, screenshot, document). */
export interface KindCount {
  kind: MediaKind;
  photos: number;
}

/** A dominant color across the library, with how many photos carry it. */
export interface ColorCount {
  name: string;
  hex: string;
  photos: number;
}

/** A live share whose scope reaches into a vault. */
export interface VaultShare {
  share: number;
  /** The share's name, as its peer sees it. */
  name: string;
  /** The peer's name. */
  peer: string | null;
  shared_at: number;
}

/**
 * A part of the library the owner has put away (spec §9.1).
 *
 * The list is visible whether or not a vault is open — you have to be able
 * to find one to unlock it — and so is how much it holds. What a sealed
 * vault never gives up is what is in it.
 */
export interface Vault {
  id: number;
  name: string;
  created_at: number;
  unlocked: boolean;
  /** Whether it re-seals itself when the daemon restarts. */
  relock_on_restart: boolean;
  photos: number;
  shared_with: VaultShare[];
}

/** What becomes of a vault's photos when the vault is deleted. */
export type VaultContents =
  | { contents: 'release' }
  | { contents: 'move_to'; to: number }
  | { contents: 'forget' };

/** A folder the library watches (spec §5.1). */
export interface SourceFolder {
  path: string;
  added_at: number;
  last_scanned_at: number | null;
}

export interface Album {
  id: number;
  name: string;
  kind: string;
}

export interface ExifEntry {
  key: string;
  value: string;
}

export interface GeoLocation {
  lat: number | null;
  lon: number | null;
  alt: number | null;
  geohash: string | null;
  place_name: string | null;
  admin_area: string | null;
  country: string | null;
  /**
   * What named this place.
   *
   * `geocoder` is the bundled dataset, which knows cities of 15,000 and up
   * and will not guess past 50 km. `photo` is the address a capture app burnt
   * into the frame — better for the villages the dataset has never heard of,
   * and read by a recogniser, so occasionally misspelt.
   */
  place_source: 'geocoder' | 'photo' | null;
}

/** Technical quality measured at ingest (spec §6 Pass 1). */
export interface Quality {
  sharpness: number;
  exposure: number;
  resolution: number;
  score: number;
}

/** The burst a frame belongs to, and which frame is the keeper. */
export interface Burst {
  id: string;
  size: number;
  best_id: number | null;
}

/** A stored VLM description of a photo. */
export interface CaptionInfo {
  model: string;
  pass_version: number;
  text: string;
}

/** A region of text read out of the image (OCR). */
export interface OcrRegionInfo {
  text: string;
  confidence: number;
}

/** What kind of image this is — photographs, or the synthetic strays. */
export type MediaKind = 'photo' | 'screenshot' | 'document';

/** One dominant color: a searchable name, the pixel value, the share. */
export interface Swatch {
  name: string;
  hex: string;
  fraction: number;
}

/** How a photo looks: quality scores, palette, and what kind of image it is. */
export interface Appearance {
  kind: MediaKind;
  sharpness: number;
  exposure: number;
  colorfulness: number;
  aesthetic: number;
  colors: Swatch[];
}

/** A stored tag (AI object label or user keyword). */
export interface TagInfo {
  tag: string;
  source: 'user' | 'ai';
  confidence: number;
}

export interface PhotoDetails {
  photo: PhotoSummary;
  location: GeoLocation | null;
  exif: ExifEntry[];
  captions: CaptionInfo[];
  ocr: OcrRegionInfo[];
  tags: TagInfo[];
  quality: Quality | null;
  appearance: Appearance | null;
  derived_from: Derivation | null;
  group: Burst | null;
  /** What the library thinks this photo is a photo of (spec §6 Pass 4). */
  entities: Entity[];
}

/** A detected happening from the brain layer (trip, gathering, …). */
export interface BrainEvent {
  id: number;
  kind: 'trip' | 'gathering' | 'job' | 'milestone';
  title: string;
  time_start: number;
  time_end: number;
  place: string | null;
  member_entities: number[];
}

/** A pre-written Tier-1 digest for a scope (event, month, year, place…). */
export interface Rollup {
  scope: string;
  scope_id: string;
  summary_text: string;
  stats_json: string;
  updated_at: number;
}

/** An anonymous (or labeled) person cluster from the opt-in face pass. */
export interface Person {
  cluster_id: number;
  display_name: string | null;
  faces: number;
  photos: number;
}

/**
 * Whether faces are on, what they do on this computer, and the agreement to
 * share people — asked once, only for what leaves it.
 */
export interface FacesStatus {
  /** This build can detect faces at all. */
  available: boolean;
  /** The detector is running. */
  on: boolean;
  /** When the owner turned faces off; `null` while they are on. */
  off: number | null;
  /**
   * On, but the detector is not running — and why: the owner has not said
   * where they live, or lives in Illinois and has not taken on the consent
   * of the people in their photos; it is loading (the first time,
   * downloading its models), the face key could not be read, it did not
   * load, or this build has none. Nothing new is scanned meanwhile;
   * turning faces off still deletes.
   */
  paused: 'region' | 'illinois' | 'loading' | 'key_unavailable' | 'not_loaded' | 'not_built' | null;
  /** Where the owner said they live. */
  region: string | null;
  /** In Illinois: the owner's statement that consent is theirs to get. */
  responsible: { version: string; at: number } | null;
  responsibility_text: string;
  responsibility_version: string;
  /** Years templates of people never named are kept. */
  retention_years: number;
  /** The published biometric data policy. */
  policy: string;
  /** The record of face data destroyed: dates and counts only. */
  destroyed: { at: number; reason: 'schedule' | 'person' | 'faces_off'; templates: number; people: number }[];
  /** Anything is kept — an agreement, faces or names — that turning off deletes. */
  kept: boolean;
  /** Templates are sealed at rest, under a key kept in `key_place`. */
  sealed: boolean;
  key_place: string | null;
  /** Why the key could not be loaded, when it could not. */
  key_problem: string | null;
  provider: string | null;
  stand_in: boolean | null;
  /** The agreement to share people, once given; kept until faces are turned off. */
  agreed: { version: string; at: number } | null;
  /** What faces do on this computer (`docs/faces.md`). */
  notice: string;
  /** The agreement to share people (`docs/faces-consent.md`), and its version. */
  text: string;
  version: string;
  faces: number;
  people: number;
  /** Live shares that choose photos by person. */
  person_shares: { taking_in: number; leaving_out: number };
  /**
   * Faces carried from an earlier detector, kept with their people: waiting
   * for this one to reach their photos, or not found by it.
   */
  earlier: { waiting: number; not_found: number };
  /** Present after turning faces off: what was destroyed. */
  deleted?: { faces: number; names: number; scrubbed: boolean; key_destroyed: boolean };
}

/** Photos in one capture year. */
export interface YearCount {
  year: number;
  photos: number;
}

/** A person in the circles (spec §10.3). */
export interface CirclePerson {
  cluster_id: number;
  display_name: string | null;
  photos: number;
  years: YearCount[];
}

/** Two people seen in the same photos; `a` is the lower cluster id. */
export interface CircleTie {
  a: number;
  b: number;
  photos: number;
  years: YearCount[];
}

/**
 * A paired hub, as the circles draw it (spec §10.3, federated mode): from
 * what this hub knows, never asked of the other. `person` is the cluster the
 * owner said it is — null for "no one here", absent when not said or while
 * faces are off.
 */
export interface CircleHub {
  id: number;
  name: string;
  paired_at: number;
  shares: number;
  person?: number | null;
}

/** A space and the paired hubs that are its members. */
export interface CircleSpace {
  id: number;
  name: string | null;
  members: number[];
}

export interface Circles {
  people: CirclePerson[];
  ties: CircleTie[];
  hubs: CircleHub[];
  spaces: CircleSpace[];
}

/** The "you" dashboard (spec §10.6). Times are unix millis. */
export interface YouStats {
  photos: number;
  dated: number;
  placed: number;
  first: number | null;
  last: number | null;
  months: { month: string; photos: number }[];
  places: {
    place: string;
    admin_area: string | null;
    country: string | null;
    photos: number;
    days: number;
    first: number | null;
    last: number | null;
    lat: number | null;
    lon: number | null;
  }[];
  countries: { country: string; photos: number }[];
  devices: { make: string | null; name: string; photos: number; first: number | null; last: number | null }[];
  travel: { lat: number; lon: number; photos: number }[];
  people: Person[];
}

/** An event plus its rollup and member photos. */
export interface BrainEventDetails {
  event: BrainEvent;
  rollup: Rollup | null;
  photo_ids: number[];
}

/** A node in the agent-drawn entity graph (spec §8.3 `show_graph`). */
export interface GraphNode {
  id: number;
  kind: string;
  label: string;
  photos: number;
}

/** A co-appearance link between two entities. */
export interface GraphEdge {
  a: number;
  b: number;
  photos: number;
}

/** A tool the MCP server ships, as the owner's control surface sees it. */
export interface ToolInfo {
  name: string;
  description: string;
  category: 'read' | 'presentation' | 'edit' | 'write' | 'peers' | 'faces';
  default_granted: boolean;
}

/** An agent that has talked to this library (or been pre-authorized). */
export interface AgentInfo {
  agent: string;
  calls: number;
  denied: number;
  last_seen: number | null;
  rules: number;
  connected: boolean;
}

/** An explicit per-agent rule the owner set. */
export interface GrantInfo {
  agent: string;
  tool: string;
  allowed: boolean;
}

/** One audited call. */
export interface AuditEntry {
  id: number;
  agent: string;
  tool: string;
  args_json: string;
  allowed: boolean;
  ok: boolean;
  created_at: number;
}

/** A correction folded back into the brain. */
export interface Correction {
  id: number;
  target: string;
  before_json: string | null;
  after_json: string;
  user: string;
  created_at: number;
}

/** One operation in an edit (spec §8.3). */
export interface EditOpSpec {
  op: string;
  text?: string;
  position?: 'top' | 'center' | 'bottom';
  size?: 'small' | 'medium' | 'large';
}

/** A composed-but-unsaved edit, waiting on the owner. */
export interface EditDraft {
  photo_id: number;
  preview_url: string;
  ops: EditOpSpec[];
}

/** Where a photo came from, when it was made rather than captured. */
export interface Derivation {
  photo_id: number;
  source_id: number;
  ops_json: string;
  created_by: string;
  created_at: number;
}

/** What an agent asked the screen to show (spec §8.3). */
export type PresentView =
  | { view: 'photo'; photo_id: number }
  | { view: 'results'; title: string; photo_ids: number[] }
  | { view: 'album'; album_id: number }
  | { view: 'event'; event_id: number }
  | { view: 'person'; cluster_id: number }
  | { view: 'timeline' }
  | { view: 'highlights' }
  | { view: 'comparison'; photo_ids: number[] }
  | { view: 'graph'; focus_entity: number | null; nodes: GraphNode[]; edges: GraphEdge[] }
  | { view: 'edit_preview'; photo_id: number; preview_url: string; ops: EditOpSpec[] };

export type ServerEvent =
  | { type: 'scan_started'; root: string }
  | { type: 'photo_imported'; id: number; path: string }
  | { type: 'photo_skipped'; path: string }
  | { type: 'photo_failed'; path: string; error: string }
  | { type: 'photo_moved'; id: number; path: string }
  | { type: 'photo_unreadable'; id: number; path: string }
  | { type: 'photo_missing'; id: number; path: string }
  | {
      type: 'scan_complete';
      imported: number;
      moved: number;
      unreadable: number;
      skipped: number;
      failed: number;
    }
  | { type: 'ocr_started'; pending: number }
  | { type: 'photo_text_found'; id: number; text: string }
  | { type: 'ocr_complete'; scanned: number; with_text: number; tiered_sensitive: number }
  | { type: 'appearance_started'; pending: number }
  | {
      type: 'appearance_complete';
      analyzed: number;
      screenshots: number;
      documents: number;
      tiered_sensitive: number;
    }
  | { type: 'objects_started'; pending: number }
  | { type: 'objects_complete'; scanned: number; tagged: number; labels: number }
  | { type: 'faces_started'; pending: number }
  | { type: 'faces_complete'; scanned: number; faces: number; clusters: number }
  | { type: 'caption_started'; pending: number }
  | { type: 'photo_captioned'; id: number; caption: string }
  | { type: 'caption_complete'; captioned: number }
  | { type: 'embed_complete'; embedded: number }
  | { type: 'bursts_grouped'; groups: number }
  | { type: 'places_corroborated'; refiled: number }
  | { type: 'brain_updated'; entities: number; events: number; rollups: number }
  | { type: 'present'; agent: string; view: PresentView };

// ---------------------------------------------------------------------------
// Sharing between hubs (spec §9.2–§9.3)
// ---------------------------------------------------------------------------

/**
 * What a peer may do. In a space, `view` is a *share* and `contribute` and
 * `curate` (add and take out) are *collaborations*; `curate` is a space's alone.
 */
export type ShareRole = 'view' | 'contribute' | 'curate' | 'admin';
export type ContentLevel = 'none' | 'thumbnails' | 'full';
export type MemoryLevel = 'none' | 'facts' | 'rich';

/** A hub this library has paired with. Its key is its identity. */
export interface Peer {
  id: number;
  endpoint: string;
  name: string;
  addr_hint: string | null;
  paired_at: number;
  /** The relay it said it leaves things on while it is offline. */
  relay_hint: string | null;
  /**
   * Whose hub it is, as the owner said — face-layer data, so all three are
   * absent while faces are off or paused. `anchored` with no `person`: the
   * owner said it is none of the people in their photos.
   */
  anchored?: boolean;
  person?: AnchoredPerson | null;
  /** A named person its name says it is, to ask about — never assumed. */
  suggested_person?: AnchoredPerson | null;
}

/** A person a paired hub is anchored to. */
export interface AnchoredPerson {
  key: string;
  cluster_id: number;
  name: string;
}

/** A paired hub, as the person page lists the ones that are theirs. */
export interface PairedHub {
  id: number;
  name: string;
}

/**
 * One kind of photo a share takes in or leaves out: every field given must
 * hold. To take a photo in, only the owner's own tags count; to leave one
 * out, any tag does.
 */
export interface Selection {
  album?: number;
  /** Only while it is unlocked, only live — never onto a relay. */
  vault?: number;
  /** A town, or an area: `Illinois` takes in `St. Clair County, Illinois`. */
  place?: string;
  /** Taken at or after, ms. */
  taken_from?: number;
  /** Taken before, ms. */
  taken_to?: number;
  tag?: string;
  /** Somewhere under this folder. */
  folder?: string;
  /**
   * Showing this person, by their sharing key. Taking in, only photos you
   * confirmed show them — unless `unconfirmed`. Leaving out, any match, and
   * any photo not yet checked for faces.
   */
  person?: string;
  /** With `person`, taking in: also the library's unconfirmed matches. */
  unconfirmed?: boolean;
}

/** A person you have named, as the share form offers them. */
export interface NamedPerson {
  key: string;
  cluster_id: number;
  name: string;
  photos: number;
  confirmed: number;
}

/** What the owner is told about the people a scope names. */
export interface PeopleNote {
  people: { key: string; known: boolean; name: string | null }[];
  /** Photos of them waiting for you to confirm. */
  waiting: number;
  /** Photos the people it leaves out hold back — showing them, or not yet checked. */
  held_back: number;
}

/** One face the library filed under someone. */
export interface PersonFace {
  id: number;
  photo_id: number;
  bbox: string;
  cluster_id: number | null;
  confirmed: boolean;
  /** Found by an earlier detector, not (yet) by this one; kept with its person. */
  earlier: boolean;
}

/** What a share holds: any `include`, less any `exclude` (spec §9.2). */
export interface Scope {
  include: Selection[];
  exclude: Selection[];
  /** Sensitive photos the owner chose, one by one, to send anyway (§9.1). */
  sensitive?: number[];
}

/** What this library shares with a peer. */
export interface OutgoingShare {
  id: number;
  /** What the peer sees it called — all they are told of the scope. */
  name: string;
  scope: Scope;
  /** The album contributions land in. */
  landing: number | null;
  /** How many photos it holds now; null once revoked. */
  photos: number | null;
  /** How many more while the vaults it names are unlocked; null once revoked. */
  sealed: number | null;
  /** Who the scope names, and what waits on them; null when nobody. */
  people: PeopleNote | null;
  peer: number;
  role: ShareRole;
  content: ContentLevel;
  memory: MemoryLevel;
  /** Whether their agents may search it through this hub (spec §8.7). */
  agents: boolean;
  /** The space it makes its peer a member of, if it does. */
  space: number | null;
  created_at: number;
  revoked_at: number | null;
}

/** A member of a space: a peer, through a share of their own. */
export interface SpaceMember {
  share: number;
  peer: number;
  role: ShareRole;
}

/**
 * A space this library owns (spec §9.4): one of its albums, which every
 * member looks at and — as their role allows — adds to and takes out of.
 */
export interface OwnedSpace {
  id: number;
  /** The album that holds it; its name is the space's. */
  album: number;
  name: string | null;
  content: ContentLevel;
  memory: MemoryLevel;
  agents: boolean;
  created_at: number;
  /** How many of the album's photos members see. */
  photos: number;
  members: SpaceMember[];
  /** Photo id → the peer who added it; photos not here are the owner's. */
  added_by: Record<string, number>;
  /**
   * Whom it is of, by sharing key, when it is a space of someone: it then
   * also holds every photo confirmed to show them.
   */
  person: string | null;
  /** What its person means right now; null for a space of no one. */
  people: PeopleNote | null;
}

/** What one turn of the relay loop did (see `relay_sync.rs`). */
export interface PublishReport {
  /** One per distinct scope shared. */
  collections: number;
  rotated: number;
  uploaded: number;
  uploaded_bytes: number;
  removed: number;
  manifests: number;
  withdrawn: number;
  contributions: number;
  /** The hub's other relays that could not be reached this time. */
  unreachable?: string[];
}

export interface SyncReport {
  shares: number;
  previews: number;
  removed: number;
}

export interface RelayStatus {
  /** Set while a turn is under way; the rest is what the last one did. */
  running?: boolean;
  at?: number;
  error?: string;
  /** `null` when this library has no relay set. */
  publish?: { ok: true; report: PublishReport } | { ok: false; error: string } | null;
  /**
   * Live connections carried through the relay: `null` when it carries
   * none (or there is no relay). `home` is set once this hub is reachable
   * through it.
   */
  live?: { ok: true; url: string; home: string | null } | { ok: false; error: string } | null;
  collected?: Array<
    { peer: number; ok: true; report: SyncReport } | { peer: number; ok: false; error: string }
  >;
}

export interface SharingOverview {
  /** `null` when sharing is not running in this daemon. */
  hub: { id: string; name: string } | null;
  peers: Peer[];
  shares: OutgoingShare[];
  spaces: OwnedSpace[];
  relay: { addr: string | null; status: RelayStatus | null };
}

/**
 * An answer about a peer's shares. `offline` when the peer could not be
 * reached and this is what it last left on its relay, collected `synced_at`.
 */
export interface Reached {
  offline: boolean;
  synced_at?: number;
}

/** What a peer's share keeps on this computer, to look through offline. */
export interface Kept {
  /** Its originals are collected ahead from the peer's relay. */
  keep: boolean;
  originals: number;
  bytes: number;
  /** Originals it carries that are not here yet. */
  missing: number;
}

/** A share another hub grants this one, as that hub describes it. */
export interface RemoteShare {
  id: number;
  /** What its owner called it. */
  name: string | null;
  role: ShareRole;
  content: ContentLevel;
  memory: MemoryLevel;
  photos: number;
  /** Whether this library's agents may search it; absent from older hubs. */
  agents?: boolean;
  /** Whether it is a space other members see and add to too. */
  space?: boolean;
  /** In a space, who else is in it besides this library and the owner. */
  members?: { name: string; role: ShareRole }[];
}

/** A photo in a remote share: only as much as the share carries. */
export interface RemotePhoto {
  photo: string;
  taken_at: number | null;
  mime: string;
  width: number | null;
  height: number | null;
  place?: string | null;
  area?: string | null;
  caption?: string | null;
  /** In a space, whether this library added it. */
  mine?: boolean;
  /** In a space, which other member added it; neither this nor `mine` means the owner did. */
  by?: string;
  /** Asked out while the owner was away; the owner has not decided yet. */
  leaving?: boolean;
}

/** A forgotten gem and what makes it one. */
export interface Gem {
  photo: PhotoSummary;
  /** The trip or gathering it was taken at. */
  occasion: string | null;
  /** Whether a caption says people are in it. */
  people: boolean;
}

/** How a space's story is told (see `tessera-ai/src/story.rs`). */
export type StoryKind = 'event' | 'progress' | 'year';

export interface StoryPhoto {
  /** Content hash. */
  photo: string;
  /** Its id in this library, when it is in this library. */
  id?: number;
  taken_at: number | null;
  place?: string;
  caption?: string;
  by: string;
  /** How good a photograph it is, 0–1, when known. */
  score?: number;
}

export interface Story {
  kind: StoryKind;
  title: string;
  when: string | null;
  summary: string;
  people: { name: string; photos: number }[];
  chapters: {
    heading: string;
    text: string;
    /** Its best photo's content hash, when its photos are scored. */
    cover?: string;
    moments: { photos: StoryPhoto[]; angles: number }[];
  }[];
}

/** A removal asked while the owner was away, which the owner refused. */
export interface RefusedRemoval {
  share: number;
  photo: string;
  asked_at: number;
  refused: string;
}

export interface PeerAuditEntry {
  id: number;
  request: string;
  share: number | null;
  allowed: boolean;
  detail: string;
  created_at: number;
}

/** A screenshot holding a photograph, still to decide (spec §10.4). */
export interface Rescuable {
  screenshot: number;
  /** Where the photograph is: [x, y, w, h] as fractions of the frame. */
  within: [number, number, number, number];
  taken_at: number | null;
}

/** A set of photos the library thinks is worth gathering (spec §10.4). */
export interface Suggestion {
  /** What an answer is recorded against. */
  key: string;
  kind: 'together' | 'faded' | 'occasion';
  /** The album it would make. */
  title: string;
  sentence: string;
  /** Oldest first. */
  photos: number[];
  from: number;
  to: number;
  /** Read from the face layer. */
  from_faces: boolean;
}

/** The library's encryption, as the Security screen shows it. */
export interface SecurityStatus {
  /** The database is encrypted under the library key. */
  encrypted: boolean;
  /** Where the library key is kept, when encrypted. */
  key_place: string | null;
  /** What opening the library had to say: just encrypted, or why it could not be. */
  note: string | null;
  /** When the owner confirmed they wrote the recovery words down. */
  words_confirmed: number | null;
  thumbnails_sealed: boolean;
  face_key_place: string | null;
}

/** One of the datasets an export can hold (spec §13.2). */
export type ExportKind = 'captions' | 'graph' | 'questions' | 'corrections' | 'receipts';

/** The use the owner allows of an export; signed with it. */
export type ExportUsage = 'owner-only' | 'view-only' | 'family-use' | 'no-training';

export interface ExportOptions {
  kinds: ExportKind[];
  include_sensitive: boolean;
  pictures: boolean;
  usage: ExportUsage;
}

/** What an export holds — the thing its hub signed. */
export interface ExportManifest {
  format: string;
  made_at: string;
  hub: string;
  usage: ExportUsage;
  includes_sensitive: boolean;
  photos: number;
  pictures: number;
  files: { name: string; records: number; bytes: number; blake3: string }[];
}

export interface ExportEntry {
  name: string;
  path: string;
  /** Present when the folder holds an export that can be read. */
  manifest?: ExportManifest;
  by_this_hub?: boolean;
  /** Why it could not be read, when it could not. */
  problem?: string;
}

export interface ExportList {
  root: string;
  exports: ExportEntry[];
}

export interface ExportMade {
  name: string;
  path: string;
  report: {
    manifest: ExportManifest;
    sensitive_held_back: number;
    summaries_held_back: number;
    pictures_missing: number;
    /** Datasets asked for that the library has nothing to put in yet. */
    empty: ExportKind[];
  };
}

export interface ExportChecked {
  name: string;
  ok: boolean;
  by_this_hub: boolean;
  problems: string[];
  manifest: ExportManifest;
}

/** Every receipt at once: how many, how many owed, and their Merkle root. */
export interface ReceiptTally {
  receipts: number;
  owed: number;
  root: string | null;
  hub: string | null;
}

/** One photo's receipt, checked (spec §14.1). */
export interface PhotoReceipt {
  receipt: { content_hash: string; received_at: number; hub: string; signature: string } | null;
  signed?: boolean;
  by_this_hub?: boolean;
  file?: 'same' | 'changed' | 'missing';
}
