import { useState } from 'react'
import { Link } from 'react-router'
import { Card, Field, Form } from '../../../shared/ui.tsx'
import { useSubmit } from '../../../shared/useSubmit.ts'
import { authApi } from '../api.ts'
import { useAuth } from '../context.ts'
import { NewPasswordField } from '../PasswordField.tsx'

export function SignUpPage() {
  const { signIn } = useAuth()
  const [name, setName] = useState('')
  const [login, setLogin] = useState('')
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const [created, setCreated] = useState(false)
  const state = useSubmit(async () => {
    // If only the sign-in failed last time, the account is there already.
    if (!created) {
      await authApi.signUp({ name, login, email, password })
      setCreated(true)
    }
    await signIn(login, password)
  })

  return (
    <Card title="Sign up">
      <Form button={created ? 'Sign in' : 'Sign up'} state={state}>
        <Field label="Name" autoComplete="name" value={name} onChange={setName} />
        <Field
          label="Login"
          autoComplete="username"
          hint="3 to 32 letters, digits, dots, dashes or underscores."
          value={login}
          onChange={setLogin}
        />
        <Field
          label="Email"
          type="email"
          autoComplete="email"
          hint="We will send you a link to confirm it."
          value={email}
          onChange={setEmail}
        />
        <NewPasswordField label="Password" value={password} onChange={setPassword} />
      </Form>
      <p>
        Have an account? <Link to="/sign-in">Sign in</Link>
      </p>
    </Card>
  )
}
