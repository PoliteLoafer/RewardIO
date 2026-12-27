import { request } from '../../shared/api.ts'

/*
 * The auth endpoints. The contract is in docs/back/auth/api.md; change the two together.
 */

export type Role = 'User' | 'Admin'

/** What the API shows of a user. There is no id. */
export interface User {
  login: string
  name: string
  email: string
  /** Whether the user followed a link sent to `email`. */
  email_verified: boolean
  role: Role
}

export interface SignUpRequest {
  login: string
  password: string
  name: string
  email: string
}

export const authApi = {
  signUp: (data: SignUpRequest) => request<User>('POST', '/signup', data),
  signIn: (login: string, password: string) =>
    request<User>('POST', '/signin', { login, password }),
  me: () => request<User>('GET', '/me'),
  signOut: () => request<void>('POST', '/logout'),
  signOutEverywhere: () => request<void>('POST', '/logout-all'),
  changePassword: (currentPassword: string, newPassword: string) =>
    request<void>('PUT', '/me/password', {
      current_password: currentPassword,
      new_password: newPassword,
    }),
  sendVerificationEmail: () => request<void>('POST', '/me/verification-email'),
  verifyEmail: (token: string) => request<void>('POST', '/email/verify', { token }),
  forgotPassword: (email: string) => request<void>('POST', '/password/forgot', { email }),
  resetPassword: (token: string, newPassword: string) =>
    request<void>('POST', '/password/reset', { token, new_password: newPassword }),
}
