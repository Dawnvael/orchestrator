import { test, expect } from '@playwright/test'

test('project switch, search, navigation, details, and history', async ({ page }) => {
  await page.goto('/')
  await page.getByRole('button', { name: /Atlas Studio/ }).click()
  await expect(page).toHaveURL(/projects\/1$/)
  await expect(page.locator('.node')).toHaveCount(8)
  await page.getByRole('button', { name: '折叠 G3 下级目标' }).click()
  await expect(page.locator('.node')).toHaveCount(6)
  await page.keyboard.press('Control+k')
  await page.getByRole('searchbox').fill('Echo')
  await page.keyboard.press('Enter')
  await expect(page).toHaveURL(/goals\/6$/)
  await expect(page.getByText('支持平移、缩放、分支折叠与定位。')).toBeVisible()
  await page.getByRole('tab', { name: '运行' }).click()
  await expect(page.getByText('已确认')).toBeVisible()
  await page.reload()
  await expect(page.getByText('已确认')).toBeVisible()
  await page.getByRole('tab', { name: '消息' }).click()
  await expect(page.getByText('已投递')).toBeVisible()
  await page.getByRole('tab', { name: '历史' }).click()
  await expect(page.getByText('委托子目标')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.locator('.node')).toHaveCount(8)
  await page.getByRole('button', { name: '项目动态' }).first().click()
  await page.getByText('加载更早记录').click()
  await expect(page.locator('article')).toHaveCount(10)
  await page.keyboard.press('Escape')
  await page.locator('.project-switch').click()
  await page.getByRole('button', { name: /Sandbox/ }).click()
  await expect(page.getByText('项目中还没有目标')).toBeVisible()
})

test('graph controls, list, filters and refresh', async ({ page }) => {
  await page.goto('/projects/1')
  await page.locator('.node-body').first().click()
  await expect(page.getByText('验收条件')).toBeVisible()
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: '分支显示' }).click()
  await page.getByText('仅显示直属目标').click()
  await expect(page.locator('.node')).toHaveCount(4)
  await page.getByRole('button', { name: '列表', exact: true }).click()
  await expect(page.locator('tbody tr')).toHaveCount(4)
  await page.getByRole('button', { name: /需要关注/ }).click()
  await expect(page.locator('.choice')).toHaveCount(2)
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: '筛选已暂停' }).click()
  await page.locator('.choice').click()
  await expect(page.getByText('暂停来源')).toBeVisible()
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: '刷新', exact: true }).click()
  await expect(page.getByText('已刷新')).toBeVisible()
})

test('narrow layout keeps project actions reachable', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 760 })
  await page.goto('/projects/1')
  await page.locator('.node-body').first().click()
  await page.getByRole('button', { name: '关闭', exact: true }).click()
  await page.getByRole('button', { name: '打开侧栏' }).click()
  await page.locator('.root-choice').nth(1).click()
  await expect(page.getByRole('heading', { name: '优化 Agent 调度' })).toBeVisible()
  expect(await page.evaluate(() => document.body.scrollWidth)).toBe(375)
})

test('fit, search and navigate across a thousand goals', async ({ page }) => {
  await page.route('**/projects/1/tree', async (route) => {
    const response = await route.fetch()
    const { goals } = await response.json()
    await route.fulfill({
      json: {
        project: 1,
        goals: Array.from({ length: 1000 }, (_, i) => ({
          ...goals[0],
          parent: Math.floor((i + 1) / 2),
          id: i + 1,
          title: '回归样例 ' + (i + 1),
        })),
      },
    })
  })
  await page.goto('/projects/1')
  await expect(page.locator('.node').first()).toBeVisible()
  await page.keyboard.press('/')
  await page.getByRole('searchbox').fill('G1000')
  await page.keyboard.press('Enter')
  await expect(page.locator('.node.selected')).toBeInViewport()
  await expect(page.getByRole('dialog')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await page.getByRole('button', { name: '适应画布 (0)' }).click()
  await expect(page.locator('.node')).toHaveCount(1000, { timeout: 10000 })
})
