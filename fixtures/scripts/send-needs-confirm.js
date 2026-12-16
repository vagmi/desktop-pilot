// "Send report" looks like sending, so the gate asks first. Declined: the script ends.
const app = pilot.app("dev.desktop-pilot.testapp");
app.find({ id: "sendButton" }).press();
return app.find({ id: "sentLabel" }).value;
