let databaseIdentity = 'preview';

/** Called by DatabaseGate before any child can restore or save a draft. */
export function setRecoveryDatabaseIdentity(identity: string): void {
  if (!identity?.trim()) throw new Error('Missing learning database identity');
  databaseIdentity = identity;
}

export function recoveryStorageKey(key: string): string {
  return `wordbrain:recovery:${databaseIdentity}:${key}`;
}
