import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwind from '@tailwindcss/vite'
import { fileURLToPath } from 'node:url'

export default defineConfig(({ mode }) => {
  const mock = mode === 'mock'
  const backend = 'http://127.0.0.1:' + (process.env.ORCH_WEB_PORT || '18766')
  return {
    plugins: [
      react(),
      tailwind(),
      {
        name: 'orch-local-api',
        apply: 'serve',
        async configureServer(server) {
          if (mock) {
            const { mockApi } = await import('./mocks/server.ts')
            server.middlewares.use('/api/mock', mockApi)
          }
        },
        async transformIndexHtml(html) {
          if (mock) return html.replace('__ORCH_LIBRARY__', 'mock')
          const page = await fetch(backend).then((r) => r.text())
          const id = page.match(/name="orch-library" content="([a-f0-9]+)"/)?.[1]
          if (!id) throw new Error('请核对 orch serve 的 Web 端口')
          return html.replace('__ORCH_LIBRARY__', id)
        },
      },
    ],
    server: {
      host: '127.0.0.1',
      cors: false,
      proxy: mock
        ? undefined
        : {
            '/api/': {
              target: backend,
              changeOrigin: true,
              configure(proxy) {
                proxy.on('proxyReq', (request, incoming) => {
                  if (incoming.headers.origin === 'http://' + incoming.headers.host) {
                    request.setHeader('Origin', backend)
                  }
                })
              },
            },
          },
    },
    resolve: { alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) } },
    build: {
      assetsInlineLimit: 0,
      license: { fileName: 'assets/licenses.txt' },
      rolldownOptions: {
        output: {
          codeSplitting: {
            groups: [
              { name: 'react', test: /node_modules\/(react|react-dom|scheduler)\// },
              { name: 'motion', test: /node_modules\/(motion|motion-dom|motion-utils|framer-motion)\// },
            ],
          },
        },
      },
    },
  }
})
