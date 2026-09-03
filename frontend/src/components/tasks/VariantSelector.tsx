import { memo, forwardRef, useCallback, useEffect, useMemo, useState } from 'react';
import { ChevronDown, Settings2 } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { SearchableDropdownContainer } from '@/components/ui-new/containers/SearchableDropdownContainer';
import { cn } from '@/lib/utils';
import { useDiscoveredModels } from '@/hooks/useDiscoveredModels';
import {
  buildModelOptions,
  matchesModelSearch,
  type ModelOption,
} from '@/utils/modelOptions';
import type { BaseCodingAgent, ExecutorConfig } from 'shared/types';

type Props = {
  currentProfile: ExecutorConfig | null;
  selectedVariant: string | null;
  onChange: (variant: string | null) => void;
  /** Which agent these variants belong to; enables discovered-model metadata. */
  executor?: BaseCodingAgent | null;
  disabled?: boolean;
  className?: string;
};

const VariantSelectorInner = forwardRef<HTMLButtonElement, Props>(
  (
    { currentProfile, selectedVariant, onChange, executor, disabled, className },
    ref
  ) => {
    // Bump-effect animation when cycling through variants
    const [isAnimating, setIsAnimating] = useState(false);
    useEffect(() => {
      if (!currentProfile) return;
      setIsAnimating(true);
      const t = setTimeout(() => setIsAnimating(false), 300);
      return () => clearTimeout(t);
    }, [selectedVariant, currentProfile]);

    const discovered = useDiscoveredModels();

    const options = useMemo(
      () =>
        buildModelOptions(
          currentProfile ? Object.keys(currentProfile) : [],
          executor,
          discovered
        ),
      [currentProfile, executor, discovered]
    );

    const handleSelect = useCallback(
      (option: ModelOption) => onChange(option.variant),
      [onChange]
    );

    const selectedLabel = useMemo(
      () =>
        options.find((option) => option.variant === selectedVariant)?.label ??
        selectedVariant ??
        'DEFAULT',
      [options, selectedVariant]
    );

    if (!currentProfile) return null;

    if (options.length === 0) {
      return (
        <Button
          ref={ref}
          variant="outline"
          size="sm"
          className={cn(
            'h-10 w-24 px-2 flex items-center justify-between',
            className
          )}
          disabled
        />
      );
    }

    return (
      <SearchableDropdownContainer<ModelOption>
        items={options}
        selectedValue={selectedVariant}
        getItemKey={(option) => option.variant}
        getItemLabel={(option) => option.label}
        // Search spans provider and description, not just the label, so large
        // discovered lists (OpenCode returns hundreds) stay navigable.
        filterItem={matchesModelSearch}
        onSelect={handleSelect}
        contentClassName="w-72"
        placeholder="Search models"
        emptyMessage="No models found"
        getItemBadge={(option) => option.provider ?? undefined}
        getItemIcon={null}
        trigger={
          <Button
            ref={ref}
            variant="secondary"
            size="sm"
            className={cn(
              'px-2 flex items-center justify-between transition-all',
              isAnimating && 'scale-105 bg-accent',
              className
            )}
            disabled={disabled}
          >
            <Settings2 className="h-3 w-3 mr-1 flex-shrink-0" />
            <span className="text-xs truncate flex-1 text-left">
              {selectedLabel}
            </span>
            <ChevronDown className="h-3 w-3 ml-1 flex-shrink-0" />
          </Button>
        }
      />
    );
  }
);

VariantSelectorInner.displayName = 'VariantSelector';
export const VariantSelector = memo(VariantSelectorInner);
