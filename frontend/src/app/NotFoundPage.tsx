import { ButtonLink } from '../shared/Button.tsx'
import { Card } from '../shared/ui.tsx'

export function NotFoundPage() {
  return (
    <Card title="Page not found">
      <p>
        <ButtonLink to="/">Go to the start page</ButtonLink>
      </p>
    </Card>
  )
}
