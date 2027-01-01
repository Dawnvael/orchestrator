import { createRoot } from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { BrowserRouter, Routes, Route } from 'react-router'
import { MotionConfig } from 'motion/react'
import { Tooltip } from '@base-ui/react/tooltip'
import App from './App'
import './styles.css'

// Drop the private authorization path before the router records browser history.
const params = new URLSearchParams(location.search)
if (!location.pathname.startsWith('/projects/')) {
  const project = Number(params.get('project'))
  const goal = Number(params.get('goal'))
  const path = project > 0 ? '/projects/' + project + (goal > 0 ? '/goals/' + goal : '') : '/'
  history.replaceState(null, '', path)
}
const client = new QueryClient({
  defaultOptions: {
    queries: {
      retry: false,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
      staleTime: 0,
    },
  },
})
createRoot(document.getElementById('root')!).render(
  <QueryClientProvider client={client}>
    <MotionConfig reducedMotion="user">
      <Tooltip.Provider delay={450}>
        <BrowserRouter>
          <Routes>
            <Route path="/" element={<App />} />
            <Route path="/projects/:projectId" element={<App />} />
            <Route path="/projects/:projectId/goals/:goalId" element={<App />} />
          </Routes>
        </BrowserRouter>
      </Tooltip.Provider>
    </MotionConfig>
  </QueryClientProvider>,
)
