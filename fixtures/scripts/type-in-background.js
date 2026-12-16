// Focus a field and type with background key events; the front app keeps focus.
// type() replaces the text; { append: true } adds to it. Same result whatever had focus.
const app = pilot.app("dev.desktop-pilot.testapp");
const field = app.find({ id: "nameField" });
field.type("Grace");
field.type(" Hopper", { append: true });
return app.waitFor({ id: "nameField", value: "Grace Hopper" }).value;
