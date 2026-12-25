import { existsSync } from 'node:fs';
import path from 'node:path';
import { REPO_ROOT, writeConfigTemplate } from './server';

export default async function globalSetup() {
  const index = path.join(REPO_ROOT, 'frontend/dist/index.html');
  if (!existsSync(index)) {
    throw new Error(
      'frontend/dist is missing. Run `pnpm run test:e2e` from the repo root, ' +
        'which builds the frontend first.'
    );
  }
  await writeConfigTemplate();
}
