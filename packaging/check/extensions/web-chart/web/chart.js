// Draws the bars of a chart file: { "title": "...", "values": { "label": number } }.
const svg = document.getElementById("chart");
const NS = "http://www.w3.org/2000/svg";

function draw(chart) {
  document.getElementById("title").textContent = chart.title;
  svg.replaceChildren();
  const entries = Object.entries(chart.values);
  const peak = Math.max(...entries.map(([, value]) => value), 1);
  const width = 100 / entries.length;
  entries.forEach(([label, value], index) => {
    const height = (value / peak) * 80;
    const bar = document.createElementNS(NS, "rect");
    bar.setAttribute("x", `${index * width + width * 0.15}%`);
    bar.setAttribute("width", `${width * 0.7}%`);
    bar.setAttribute("y", `${90 - height}%`);
    bar.setAttribute("height", `${height}%`);
    bar.setAttribute("rx", "4");
    svg.append(bar);
    const name = document.createElementNS(NS, "text");
    name.setAttribute("x", `${index * width + width / 2}%`);
    name.setAttribute("y", "98%");
    name.setAttribute("text-anchor", "middle");
    name.textContent = label;
    svg.append(name);
  });
  document.getElementById("status").textContent =
    `${entries.length} bars drawn by the web page of the extension.`;
  vireo.postMessage({ type: "drawn", bars: entries.length });
}

vireo.onmessage = (message) => {
  if (message.type !== "chart") return;
  try {
    draw(JSON.parse(message.text));
  } catch (error) {
    document.getElementById("status").textContent = `The file is not a chart: ${error.message}`;
  }
};

vireo.postMessage({ type: "ready" });
