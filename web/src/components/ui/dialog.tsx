import { Dialog } from '@base-ui/react/dialog'
import { X } from 'lucide-react'
import { useRef, type ReactNode } from 'react'
import { cn } from '@/lib/utils'

export function Panel({
  title,
  children,
  close,
  placement = 'center',
  actions,
}: {
  title: string
  children: ReactNode
  close: () => void
  placement?: 'center' | 'right' | 'left'
  actions?: ReactNode
}) {
  const closeButton = useRef<HTMLButtonElement>(null)
  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open) close()
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-40 bg-black/15" />
        <Dialog.Popup
          initialFocus={placement === 'center' ? true : closeButton}
          className={cn('panel', placement)}
          aria-describedby={undefined}
        >
          <div className="panel-heading">
            <Dialog.Title className="min-w-0 flex-1 truncate">{title}</Dialog.Title>
            {actions}
            <Dialog.Close ref={closeButton} aria-label="关闭" className="icon-btn">
              <X />
            </Dialog.Close>
          </div>
          {children}
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
