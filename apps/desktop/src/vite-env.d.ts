/// <reference types="vite/client" />

interface ImportMetaEnv {
  /** Base URL of the tessera-server daemon (defaults to http://127.0.0.1:4321). */
  readonly VITE_TESSERA_API?: string;
}
