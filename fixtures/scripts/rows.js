// Loops and conditions in one model call: press Increment until the count is 5,
// select the last row after scrolling to the bottom, and report what is visible.
const app = pilot.app("dev.desktop-pilot.testapp");
const count = () => Number(app.find({ id: "countLabel" }).value.replace("Count: ", ""));
while (count() < 5) app.find({ id: "incrementButton" }).press();

app.find({ role: "AXScrollBar" }).setPosition(1);
const rows = app.findAll({ role: "AXRow", visible: true });
rows[rows.length - 1].select();
app.waitFor({ id: "selectionLabel", value: "Selected: Row 20" });

const visible = app.findAll({ role: "AXTextField", visible: true })
  .map((e) => e.value)
  .filter((v) => v && v.startsWith("Row "));
pilot.log("visible rows:", visible);
return { count: count(), selected: app.find({ id: "selectionLabel" }).value, visible };
