import { Link } from 'react-router'
import { Card } from '../shared/ui.tsx'

export function NotFoundPage() {
  return (
    <Card title="Page not found">
      <p>
        <Link to="/">Go to the start page</Link>
      </p>
    </Card>
  )
}
