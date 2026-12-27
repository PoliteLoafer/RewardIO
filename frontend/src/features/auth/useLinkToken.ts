import { useEffect, useState } from 'react'
import { useLocation, useNavigate } from 'react-router'

/**
 * The token of an emailed link, which comes after `#token=`, or `null` if there is none. The token
 * leaves the address bar at once, so it does not stay in the history or get copied with the address.
 */
export function useLinkToken(): string | null {
  const { hash, pathname } = useLocation()
  const navigate = useNavigate()
  const [token, setToken] = useState(() => tokenIn(hash))

  useEffect(() => {
    const fresh = tokenIn(hash)
    if (fresh === null) return
    setToken(fresh)
    void navigate(pathname, { replace: true })
  }, [hash, pathname, navigate])

  return token
}

function tokenIn(hash: string): string | null {
  return new URLSearchParams(hash.slice(1)).get('token')
}
