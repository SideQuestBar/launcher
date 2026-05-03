import { defineConfig } from '@pandacss/dev';
import { animationStyles } from '@/theme/animation-styles';
import { amber } from '@/theme/colors/amber';
import { green } from '@/theme/colors/green';
import { mauve } from '@/theme/colors/mauve';
import { red } from '@/theme/colors/red';
import { conditions } from '@/theme/conditions';
import { globalCss } from '@/theme/global-css';
import { keyframes } from '@/theme/keyframes';
import { layerStyles } from '@/theme/layer-styles';
import { recipes, slotRecipes } from '@/theme/recipes';
import { textStyles } from '@/theme/text-styles';
import { colors } from '@/theme/tokens/colors';
import { durations } from '@/theme/tokens/durations';
import { shadows } from '@/theme/tokens/shadows';
import { zIndex } from '@/theme/tokens/z-index';

export default defineConfig({
  // Whether to use css reset (project has its own in App.css)
  preflight: false,

  // Where to look for your css declarations
  include: ['./src/**/*.{js,jsx,ts,tsx}', './pages/**/*.{js,jsx,ts,tsx}'],

  // Files to exclude
  exclude: [],

  // Useful for theme customization
  theme: {
    extend: {
      animationStyles: animationStyles,
      recipes: recipes,
      slotRecipes: slotRecipes,
      keyframes: keyframes,
      layerStyles: layerStyles,
      textStyles: textStyles,

      tokens: {
        colors: colors,
        durations: durations,
        zIndex: zIndex,
      },

      semanticTokens: {
        colors: {
          fg: {
            default: {
              value: {
                _light: '{colors.gray.12}',
                _dark: '{colors.gray.12}',
              },
            },

            muted: {
              value: {
                _light: '{colors.gray.11}',
                _dark: '{colors.gray.11}',
              },
            },

            subtle: {
              value: {
                _light: '{colors.gray.10}',
                _dark: '{colors.gray.10}',
              },
            },
          },

          border: {
            value: {
              _light: '{colors.gray.4}',
              _dark: '{colors.gray.4}',
            },
          },

          error: {
            value: {
              _light: '{colors.red.9}',
              _dark: '{colors.red.9}',
            },
          },

          amber: amber,
          gray: mauve,
          red: red,
          green: green,
        },

        shadows: shadows,

        radii: {
          l1: {
            value: '{radii.xs}',
          },

          l2: {
            value: '{radii.sm}',
          },

          l3: {
            value: '{radii.md}',
          },
        },
      },
    },
  },

  // The output directory for your css system
  outdir: 'styled-system',

  globalCss: globalCss,
  conditions: conditions,
});
