-- Counts words in the selection, or in the whole file when nothing is
-- selected, and reports the result as a notification.

local function count_words(text: string): number
	local words = 0
	for _ in string.gmatch(text, "%S+") do
		words += 1
	end
	return words
end

vireo.commands.register("vireo.word-count.count", function(ctx)
	local selected = ctx.selection ~= ""
	local text = if selected then ctx.selection else (ctx.text or "")
	local words = count_words(text)
	local noun = if words == 1 then "word" else "words"
	local scope = if selected then "the selection" else "this file"
	vireo.window.show_message(string.format("%d %s in %s.", words, noun, scope))
end)
