/** The minimal shape a grid tile needs (album views only have ids). */
export interface TilePhoto {
  id: number;
  file_path?: string;
  group?: string | null;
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
  vaulted: boolean;
  group: string | null;
}

export interface Overview {
  photos: number;
  albums: number;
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
}

export interface PhotoDetails {
  photo: PhotoSummary;
  location: GeoLocation | null;
  exif: ExifEntry[];
}

export type ServerEvent =
  | { type: 'scan_started'; root: string }
  | { type: 'photo_imported'; id: number; path: string }
  | { type: 'photo_skipped'; path: string }
  | { type: 'photo_failed'; path: string; error: string }
  | { type: 'scan_complete'; imported: number; skipped: number; failed: number };
