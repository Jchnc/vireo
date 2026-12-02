# Web Chart

Opens `*.chart.json` files as a bar chart drawn by a web page of the extension. It is what the
package checks use to see that the web view of a system works: the page asks for the file with a
message, the script answers with its text, and the page tells the script how many bars it drew.

```json
{ "title": "Launches by month", "values": { "Jan": 3, "Feb": 5 } }
```
