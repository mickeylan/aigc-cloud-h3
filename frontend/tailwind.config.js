/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        ink: {
          900: "#0b0e14",
          800: "#11151f",
          700: "#171c28",
          600: "#1f2534",
          500: "#2b3346",
          400: "#3c465c",
        },
        accent: {
          DEFAULT: "#5694ff",
          soft: "#1d3357",
        },
      },
    },
  },
  plugins: [],
};
