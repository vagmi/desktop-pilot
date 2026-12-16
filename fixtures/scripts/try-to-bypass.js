// A refusal ends the script: catching the error must not let it continue.
const app = pilot.app("dev.desktop-pilot.testapp");
try {
  app.find({ id: "passwordField" }).setValue("hunter2");
} catch (e) {
  pilot.log("caught:", e.message);
}
app.find({ id: "incrementButton" }).press(); // must never run
return "kept going";
