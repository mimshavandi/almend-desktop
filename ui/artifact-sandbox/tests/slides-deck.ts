// A deck with every layout and chart type of `almend.slides/1` (ADR-0024 Amendment G), for the
// slides tests.
export const DECK = {
  schema: "almend.slides/1",
  lang: "en",
  title: "Acme Robotics: seed round",
  theme: "paper",
  slides: [
    { id: "s1", layout: "title", title: "Acme Robotics", subtitle: "Seed round · December 2026", notes: "20 minutes, then questions." },
    { id: "s2", layout: "agenda", title: "Today", items: ["The problem", "Our robot", "Traction", "The round"] },
    { id: "s3", layout: "section", title: "The problem", subtitle: "Why warehouses lose money on every wrong pick" },
    {
      id: "s4",
      layout: "content",
      title: "Picking errors cost warehouses 12% of orders",
      bullets: ["Every wrong pick is a return and a refund", { text: "Labour is short everywhere", sub: ["1.2 million open roles in the EU"] }, "Fixed robots take six months to install"],
    },
    {
      id: "s5",
      layout: "content",
      title: "Revenue grows 3× a year",
      bullets: ["Six paying sites since March", "Net revenue retention 140%"],
      chart: {
        type: "bar",
        title: "Revenue, € thousands",
        alt: "Revenue rose from 120 in 2024 to 410 in 2025, with 1,250 forecast for 2026",
        categories: ["2024", "2025", "2026 (forecast)"],
        series: [{ name: "Revenue", values: [120, 410, 1250] }],
      },
    },
    {
      id: "s6",
      layout: "content",
      title: "Mis-picks fall in the first month",
      chart: {
        type: "line",
        title: "Mis-picks per 1,000 orders",
        alt: "At both pilot sites mis-picks fell from about 12 to under 3 per 1,000 orders in four weeks",
        categories: ["Week 0", "Week 1", "Week 2", "Week 3", "Week 4"],
        series: [
          { name: "Site A", values: [12.4, 8.1, 5.2, 3.3, 2.6] },
          { name: "Site B", values: [11.2, 9.4, 6.1, 3.9, 2.9] },
        ],
      },
    },
    {
      id: "s7",
      layout: "content",
      title: "Where the money goes",
      chart: {
        type: "pie",
        alt: "Of the €2M round, 45% goes to engineering, 30% to sales, 15% to operations and 10% to reserve",
        categories: ["Engineering", "Sales", "Operations", "Reserve"],
        series: [{ name: "Share", values: [45, 30, 15, 10] }],
      },
    },
    {
      id: "s8",
      layout: "content",
      title: "Bigger sites save more",
      chart: {
        type: "scatter",
        title: "Savings by site size",
        alt: "Annual savings grow with the number of daily orders, from €40k at 2,000 orders to €310k at 18,000",
        series: [
          { name: "Pilots", points: [[2000, 40], [5000, 95], [9000, 160], [12000, 210], [18000, 310]] },
          { name: "Forecast", points: [[3000, 60], [7000, 120], [15000, 250]] },
        ],
      },
    },
    {
      id: "s9",
      layout: "content",
      title: "Pilot results",
      table: { header_rows: 1, rows: [["Site", "Orders a day", "Mis-picks before", "After"], ["Rotterdam", "9,000", "1.2%", "0.3%"], ["Lyon", "5,500", "1.1%", "0.2%"]] },
    },
    {
      id: "s10",
      layout: "two-columns",
      title: "Why now",
      left: { heading: "Then", bullets: ["Fixed robots", "Six-month installs", "€400k per site"] },
      right: { heading: "Now", bullets: ["Mobile arms", "Live in a week", "€30k per site"] },
    },
    {
      id: "s11",
      layout: "comparison",
      title: "Us and the others",
      left: { heading: "Acme", bullets: ["Works on existing shelves", "Pay per pick"] },
      right: { heading: "Fixed systems", bullets: ["New racking", "Up-front licence"] },
    },
    { id: "s12", layout: "image-left", title: "The arm", image: { asset: "a".repeat(64), alt: "The Acme arm picking a box from a shelf" }, bullets: ["Six axes", "Lifts 8 kg"] },
    { id: "s13", layout: "image-right", title: "The team", image: { asset: "b".repeat(64), alt: "The five founders in the Rotterdam lab" } },
    { id: "s14", layout: "big-number", value: "€4.1B", label: "lost to picking errors in the EU each year", source: "Sector survey, 2025" },
    { id: "s15", layout: "quote", quote: "We cut mis-picks by 80% in the first month.", by: "Operations lead, pilot customer" },
    { id: "s16", layout: "title-only", title: "Questions" },
    { id: "s17", layout: "closing", title: "€2M to reach 40 sites", subtitle: "hello@acme.example" },
  ],
};
