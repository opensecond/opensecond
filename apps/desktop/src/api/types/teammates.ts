/** `POST /api/teammates/import`: add a ready-made teammate by its name. The server looks up the rest. */
export interface TeammateImportRequest {
  slug: string;
}

/** The teammate that joined, as far as the server says (older or partial replies may leave fields out). */
export interface ImportedTeammate {
  /** Its Agent id. */
  id?: string | null;
  name?: string | null;
  /** Its direct Channel, to open after the import. */
  room?: number | null;
}

export interface TeammateImportResult {
  teammate?: ImportedTeammate | null;
  /** True when it was already on your team; nothing changed. */
  existing?: boolean | null;
}
