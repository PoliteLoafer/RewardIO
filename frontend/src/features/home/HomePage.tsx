import { useUser } from '../auth/context.ts'
import { Card } from '../../shared/ui.tsx'

export function HomePage() {
  const user = useUser()

  return (
    <Card title={`Hello, ${user.name}!`}>
      <p>Your rewards will appear here.</p>
    </Card>
  )
}
