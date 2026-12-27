import { useState } from 'react'
import { Link } from 'react-router'
import { Card, Field, Form } from '../../../shared/ui.tsx'
import { useSubmit } from '../../../shared/useSubmit.ts'
import { useAuth } from '../context.ts'

/** Once signed in, `GuestOnly` sends the user on to where they wanted to go. */
export function SignInPage() {
  const { signIn } = useAuth()
  const [login, setLogin] = useState('')
  const [password, setPassword] = useState('')
  const state = useSubmit(() => signIn(login, password))

  return (
    <Card title="Sign in">
      <Form button="Sign in" state={state}>
        <Field label="Login" autoComplete="username" value={login} onChange={setLogin} />
        <Field
          label="Password"
          type="password"
          autoComplete="current-password"
          value={password}
          onChange={setPassword}
        />
      </Form>
      <p>
        <Link to="/forgot-password">Forgot your password?</Link>
      </p>
      <p>
        No account yet? <Link to="/sign-up">Sign up</Link>
      </p>
    </Card>
  )
}
