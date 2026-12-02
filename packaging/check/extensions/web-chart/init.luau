-- Sends the page the text of the file when it says it is ready, and again when the document
-- changes. The page draws the chart and sends back what it drew, which proves a message went
-- each way.
local function send(panel)
	panel:post({ type = "chart", text = panel.document:text() })
end

vireo.webview.register("check.web-chart.view", {
	on_message = function(message, panel)
		if message.type == "ready" then
			send(panel)
		elseif message.type == "drawn" then
			vireo.log("web chart drew " .. tostring(message.bars) .. " bars")
		end
	end,
	on_document = send,
})
