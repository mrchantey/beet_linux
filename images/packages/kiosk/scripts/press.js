// keeps each press with the runtime, and says which image the page is of
document.querySelector("#press").addEventListener("click", () =>
	fetch("/xrpc/org.beet.records.changeRecord?collection=com.example.kiosk.presses&rkey=self", {
		method: "POST",
		headers: { "content-type": "application/json" },
		body: JSON.stringify({ ops: [{ verb: "increment", field: "count", by: 1 }] }),
	}));
fetch("/image/build").then((response) => response.text())
	.then((build) => document.querySelector(".build").textContent = build);
