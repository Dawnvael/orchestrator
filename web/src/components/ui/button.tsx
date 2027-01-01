import { Button as Primitive } from '@base-ui/react/button'
import { Tooltip } from '@base-ui/react/tooltip'
import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '@/lib/utils'

// Base Nova button variants, adapted to the tracking toolbar.
const buttonVariants = cva(
  'group/button inline-flex shrink-0 items-center justify-center gap-2 rounded-lg bg-clip-padding font-medium whitespace-nowrap select-none transition-colors disabled:opacity-45 disabled:cursor-not-allowed [&_svg]:pointer-events-none',
  {
    variants: {
      variant: {
        ghost: 'text-muted-foreground hover:bg-muted hover:text-foreground',
        outline: 'border bg-background shadow-xs hover:bg-muted',
        primary: 'bg-foreground text-background hover:opacity-85',
      },
      size: { default: 'h-9 px-3 text-[13px]', icon: 'size-8' },
    },
    defaultVariants: { variant: 'ghost', size: 'default' },
  },
)

type ButtonProps = Omit<Primitive.Props, 'className'> &
  VariantProps<typeof buttonVariants> & { className?: string }
export function Button({ className, variant, size, ...props }: ButtonProps) {
  return (
    <Primitive
      data-slot="button"
      className={cn(buttonVariants({ variant, size }), className)}
      {...props}
    />
  )
}

export function IconButton({ label, ...props }: ButtonProps & { label: string }) {
  return (
    <Tooltip.Root>
      <Tooltip.Trigger render={<Button size="icon" aria-label={label} {...props} />} />
      <Tooltip.Portal>
        <Tooltip.Positioner sideOffset={6} className="z-60">
          <Tooltip.Popup className="rounded-md bg-foreground px-2 py-1 text-xs text-background shadow-sm">
            {label}
          </Tooltip.Popup>
        </Tooltip.Positioner>
      </Tooltip.Portal>
    </Tooltip.Root>
  )
}
