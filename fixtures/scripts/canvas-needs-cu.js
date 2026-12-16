// The canvas has no AX elements, so this step goes to computer use.
const app = pilot.app("dev.desktop-pilot.testapp");
app.find({ id: "incrementButton" }).press();
return pilot.computerUse("Click the magenta square in the canvas");
