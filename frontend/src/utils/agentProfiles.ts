import type {
  BaseCodingAgent,
  ExecutorConfig,
  ExecutorConfigs,
  ExecutorProfileId,
} from 'shared/types';

// Edits to the agent profiles document (`profiles.json`) made on the Agent
// settings page. Each returns a new document and leaves its input untouched.
// The shape is `executors[agent][configuration][agent] = settings`.

type ExecutorsMap = Record<string, Record<string, Record<string, unknown>>>;

const executorsOf = (profiles: ExecutorConfigs) =>
  profiles.executors as unknown as ExecutorsMap;

/** `profiles` with one configuration's settings replaced by `settings`. */
export function withExecutorConfig(
  profiles: ExecutorConfigs,
  executor: string,
  configuration: string,
  settings: unknown
): ExecutorConfigs {
  return {
    ...profiles,
    executors: {
      ...profiles.executors,
      [executor]: {
        ...executorsOf(profiles)[executor],
        [configuration]: { [executor]: settings },
      },
    },
  };
}

/**
 * `profiles` with a new configuration `name` for `executor`: a copy of the
 * `cloneFrom` configuration's settings if that exists, else empty settings.
 */
export function withNewConfiguration(
  profiles: ExecutorConfigs,
  executor: string,
  name: string,
  cloneFrom?: string | null
): ExecutorConfigs {
  const source = cloneFrom
    ? executorsOf(profiles)[executor]?.[cloneFrom]?.[executor]
    : undefined;
  return withExecutorConfig(profiles, executor, name, source || {});
}

/**
 * `profiles` without configuration `name` of `executor`, or `null` if there
 * is no such configuration or it is the executor's last one (an executor
 * always keeps at least one).
 */
export function withoutConfiguration(
  profiles: ExecutorConfigs,
  executor: BaseCodingAgent,
  name: string
): ExecutorConfigs | null {
  const configs = profiles.executors?.[executor];
  if (!configs?.[name]) return null;
  if (Object.keys(configs).length <= 1) return null;

  const remaining: ExecutorConfig = { ...configs };
  delete remaining[name];
  return {
    ...profiles,
    executors: { ...profiles.executors, [executor]: remaining },
  };
}

/**
 * The default-agent choice after the user picks `executor`: the current
 * variant is kept if the new executor has one by that name, else it falls
 * back to the executor's default (`null`).
 */
export function selectExecutor(
  profiles: Record<string, ExecutorConfig> | null | undefined,
  current: ExecutorProfileId | null,
  executor: string
): ExecutorProfileId {
  const variants = profiles?.[executor];
  const keepVariant = !!(
    variants &&
    current?.variant &&
    variants[current.variant]
  );
  return {
    executor: executor as BaseCodingAgent,
    variant: keepVariant ? current!.variant : null,
  };
}
