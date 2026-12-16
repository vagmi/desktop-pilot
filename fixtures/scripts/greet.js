// Turn on the feature, greet Ada, and check the result. AX only: works in the background.
const app = pilot.app("dev.desktop-pilot.testapp");
const box = app.find({ id: "featureCheckbox" });
if (box.value !== "1") box.press();
app.find({ id: "nameField" }).setValue("Ada");
app.find({ role: "AXButton", text: "Greet", exact: true }).press();
const label = app.waitFor({ id: "greetLabel", value: "Hello, Ada" }, { timeoutMs: 2000 });
return { greeting: label.value, feature: app.find({ id: "featureCheckbox" }).value };
