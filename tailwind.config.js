/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      fontFamily: {
        sans: [
          "SF Pro Display",
          "Inter",
          "Noto Sans Devanagari",
          "Noto Sans Gurmukhi",
          "system-ui",
          "-apple-system",
          "sans-serif",
        ],
        mono: ["JetBrains Mono", "Cascadia Code", "SF Mono", "monospace"],
      },
      colors: {
        surface: {
          base: "#0D0D0F",
          elevated: "rgba(28, 28, 30, 0.72)",
          hover: "rgba(44, 44, 46, 0.72)",
          border: "rgba(255, 255, 255, 0.08)",
          borderStrong: "rgba(255, 255, 255, 0.14)",
        },
        accent: {
          DEFAULT: "#0A84FF",
          hover: "#2997FF",
          muted: "rgba(10, 132, 255, 0.16)",
        },
      },
      transitionTimingFunction: {
        spring: "cubic-bezier(0.22, 1.25, 0.36, 1)",
      },
    },
  },
  plugins: [],
};
