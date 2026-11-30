import vue from 'eslint-plugin-vue'
import tseslint from 'typescript-eslint'

export default tseslint.config(
  { ignores: ['dist/**', 'dist-theme/**', 'node_modules/**'] },
  ...tseslint.configs.recommended,
  ...vue.configs['flat/recommended'],
  {
    // vue-eslint-parser 负责拆分 SFC，脚本部分交给 typescript-eslint 解析，支持 lang="ts"
    files: ['**/*.vue'],
    languageOptions: {
      parserOptions: {
        parser: tseslint.parser,
        extraFileExtensions: ['.vue'],
      },
    },
  },
  {
    // 主题源码只经 theme-sdk 取得宿主数据与类型（docs/themes.md H02、H03）；测试文件不受限
    files: ['src/themes/**/*.{ts,vue}'],
    ignores: ['src/themes/**/*.test.ts'],
    rules: {
      'no-restricted-imports': [
        'error',
        {
          patterns: [
            {
              group: [
                '**/public/**',
                '**/shared/**',
                '**/admin/**',
                '**/ui/**',
                '**/i18n/**',
                '**/stores/**',
                '**/*store*',
                '**/*Store*',
              ],
              message: '主题源码只能从 theme-sdk 取宿主数据与类型，禁止从前台、后台、共享层、UI、i18n 或 store 导入。',
            },
          ],
        },
      ],
    },
  },
)
