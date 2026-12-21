export type CloudProvider = "icloud" | "google" | "onedrive";

export interface CloudSyncFolders {
  icloud: string;
  google: string;
  onedrive: string;
}

export interface CloudSnapshot {
  id: string;
  name: string;
  modifiedAt: number;
  size: number;
}
