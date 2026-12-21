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
    const px = size === 'lg' ? 48 : size === 'sm' ? 24 : 36;
    return (
        <img
            src="/logo.png"
            alt="Rusttel pixel emblem"
            width={px}
            height={px}
            decoding="async"
            className={cn(
                'pixelated shrink-0 select-none border border-line-strong bg-[#070b09] transition-colors',
                SIZES[size],
                className,
            )}
        />
    );
}
