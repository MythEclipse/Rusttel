import { cn } from './ui';

interface BrandMarkProps {
    size?: 'sm' | 'md' | 'lg';
    className?: string;
}

const SIZES: Record<NonNullable<BrandMarkProps['size']>, string> = {
    sm: 'size-6',
    md: 'size-9',
    lg: 'size-12',
};

export function BrandMark({ size = 'md', className }: BrandMarkProps) {
    return (
        <img
            src="/logo.png"
            alt="Rusttel pixel emblem"
            width={size === 'lg' ? 48 : size === 'sm' ? 24 : 36}
            height={size === 'lg' ? 48 : size === 'sm' ? 24 : 36}
            decoding="async"
            className={cn(
                'pixelated shrink-0 select-none border border-line-strong bg-ground transition-colors',
                SIZES[size],
                className,
            )}
        />
    );
}
