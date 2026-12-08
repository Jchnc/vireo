//! What the completion of markup knows by itself: the elements, the attributes each takes, the
//! words an attribute is given, and the character references.

/// The elements, in the order that groups them by use.
pub(super) const TAGS: &str = "a abbr address area article aside audio b base bdi bdo blockquote body br button canvas caption cite code col colgroup data datalist dd del details dfn dialog div dl dt em embed fieldset figcaption figure footer form h1 h2 h3 h4 h5 h6 head header hgroup hr html i iframe img input ins kbd label legend li link main map mark menu meta meter nav noscript object ol optgroup option output p picture pre progress q rp rt ruby s samp script search section select slot small source span strong style sub summary sup table tbody td template textarea tfoot th thead time title tr track u ul var video wbr";

/// The elements that have no end tag.
pub(super) const VOID: &str =
    "area base br col embed hr img input link meta param source track wbr";

/// The elements whose content is text that is not markup.
pub(super) const RAW_TEXT: &str = "script style textarea title";

/// The attributes of every element.
pub(super) const GLOBAL_ATTRIBUTES: &str = "accesskey autocapitalize autofocus class contenteditable dir draggable enterkeyhint hidden id inert inputmode is itemid itemprop itemref itemscope itemtype lang nonce part popover role slot spellcheck style tabindex title translate";

/// The handlers of events that every element takes.
pub(super) const EVENT_ATTRIBUTES: &str = "onabort onblur onchange onclick oncontextmenu oncopy oncut ondblclick ondrag ondragend ondragenter ondragleave ondragover ondragstart ondrop onerror onfocus oninput oninvalid onkeydown onkeypress onkeyup onload onmousedown onmouseenter onmouseleave onmousemove onmouseout onmouseover onmouseup onpaste onreset onresize onscroll onselect onsubmit ontoggle onwheel";

/// The ARIA attributes.
pub(super) const ARIA_ATTRIBUTES: &str = "aria-activedescendant aria-atomic aria-autocomplete aria-busy aria-checked aria-colcount aria-colindex aria-colspan aria-controls aria-current aria-describedby aria-details aria-disabled aria-errormessage aria-expanded aria-flowto aria-haspopup aria-hidden aria-invalid aria-keyshortcuts aria-label aria-labelledby aria-level aria-live aria-modal aria-multiline aria-multiselectable aria-orientation aria-owns aria-placeholder aria-posinset aria-pressed aria-readonly aria-relevant aria-required aria-roledescription aria-rowcount aria-rowindex aria-rowspan aria-selected aria-setsize aria-sort aria-valuemax aria-valuemin aria-valuenow aria-valuetext";

/// The attributes an element takes beside the global ones, one element per line.
pub(super) const ATTRIBUTES: &str = "\
a|download href hreflang ping referrerpolicy rel target type
area|alt coords download href hreflang ping referrerpolicy rel shape target
audio|autoplay controls controlslist crossorigin loop muted preload src
base|href target
blockquote|cite
button|disabled form formaction formenctype formmethod formnovalidate formtarget name popovertarget popovertargetaction type value
canvas|height width
col|span
colgroup|span
data|value
del|cite datetime
details|name open
dialog|open
embed|height src type width
fieldset|disabled form name
form|accept-charset action autocomplete enctype method name novalidate rel target
iframe|allow allowfullscreen height loading name referrerpolicy sandbox src srcdoc width
img|alt crossorigin decoding fetchpriority height ismap loading referrerpolicy sizes src srcset usemap width
input|accept alt autocomplete capture checked dirname disabled form formaction formenctype formmethod formnovalidate formtarget height list max maxlength min minlength multiple name pattern placeholder popovertarget readonly required size src step type value width
ins|cite datetime
label|for form
li|value
link|as blocking crossorigin fetchpriority href hreflang imagesizes imagesrcset integrity media referrerpolicy rel sizes type
map|name
meta|charset content http-equiv media name
meter|form high low max min optimum value
object|data form height name type width
ol|reversed start type
optgroup|disabled label
option|disabled label selected value
output|for form name
progress|max value
q|cite
script|async blocking crossorigin defer fetchpriority integrity nomodule referrerpolicy src type
select|autocomplete disabled form multiple name required size
slot|name
source|height media sizes src srcset type width
style|blocking media
td|colspan headers rowspan
template|shadowrootmode
textarea|autocomplete cols dirname disabled form maxlength minlength name placeholder readonly required rows wrap
th|abbr colspan headers rowspan scope
time|datetime
track|default kind label src srclang
video|autoplay controls controlslist crossorigin height loop muted playsinline poster preload src width
";

/// Attributes that are written without a value.
pub(super) const BOOLEAN_ATTRIBUTES: &str = "allowfullscreen async autofocus autoplay checked controls default defer disabled formnovalidate hidden inert ismap itemscope loop multiple muted nomodule novalidate open playsinline readonly required reversed selected";

/// The words that attributes take, as `attribute|words`, or `element.attribute|words` for an
/// attribute that means something else on one element.
pub(super) const VALUES: &str = "\
autocapitalize|off none on sentences words characters
autocomplete|on off name email username new-password current-password one-time-code tel street-address postal-code country cc-number cc-exp cc-csc
button.type|submit reset button
as|audio document embed fetch font image object script style track video worker
blocking|render
contenteditable|true false plaintext-only
crossorigin|anonymous use-credentials
decoding|sync async auto
dir|ltr rtl auto
draggable|true false
enctype|application/x-www-form-urlencoded multipart/form-data text/plain
enterkeyhint|enter done go next previous search send
fetchpriority|high low auto
form.method|get post dialog
hidden|until-found hidden
inputmode|none text decimal numeric tel search email url
input.type|button checkbox color date datetime-local email file hidden image month number password radio range reset search submit tel text time url week
kind|subtitles captions descriptions chapters metadata
loading|lazy eager
ol.type|1 a A i I
popover|auto manual
popovertargetaction|toggle show hide
preload|none metadata auto
referrerpolicy|no-referrer no-referrer-when-downgrade origin origin-when-cross-origin same-origin strict-origin strict-origin-when-cross-origin unsafe-url
rel|alternate author bookmark canonical dns-prefetch external help icon license manifest modulepreload next nofollow noopener noreferrer opener preconnect prefetch preload prev search stylesheet tag
role|alert alertdialog application article banner button cell checkbox columnheader combobox complementary contentinfo definition dialog directory document feed figure form grid gridcell group heading img link list listbox listitem log main marquee math menu menubar menuitem menuitemcheckbox menuitemradio navigation none note option presentation progressbar radio radiogroup region row rowgroup rowheader scrollbar search searchbox separator slider spinbutton status switch tab table tablist tabpanel term textbox timer toolbar tooltip tree treegrid treeitem
sandbox|allow-downloads allow-forms allow-modals allow-orientation-lock allow-pointer-lock allow-popups allow-popups-to-escape-sandbox allow-presentation allow-same-origin allow-scripts allow-top-navigation allow-top-navigation-by-user-activation
scope|row col rowgroup colgroup
script.type|module importmap speculationrules text/javascript application/json
shape|rect circle poly default
spellcheck|true false
target|_blank _self _parent _top
textarea.wrap|soft hard off
translate|yes no
";

/// Character references, with what each stands for.
pub(super) const ENTITIES: &[(&str, &str)] = &[
    ("amp", "&"),
    ("lt", "<"),
    ("gt", ">"),
    ("quot", "\""),
    ("apos", "'"),
    ("nbsp", "no-break space"),
    ("shy", "soft hyphen"),
    ("ensp", "en space"),
    ("emsp", "em space"),
    ("thinsp", "thin space"),
    ("copy", "©"),
    ("reg", "®"),
    ("trade", "™"),
    ("sect", "§"),
    ("para", "¶"),
    ("deg", "°"),
    ("plusmn", "±"),
    ("times", "×"),
    ("divide", "÷"),
    ("micro", "µ"),
    ("middot", "·"),
    ("bull", "•"),
    ("hellip", "…"),
    ("ndash", "–"),
    ("mdash", "—"),
    ("lsquo", "‘"),
    ("rsquo", "’"),
    ("ldquo", "“"),
    ("rdquo", "”"),
    ("laquo", "«"),
    ("raquo", "»"),
    ("euro", "€"),
    ("pound", "£"),
    ("yen", "¥"),
    ("cent", "¢"),
    ("larr", "←"),
    ("rarr", "→"),
    ("uarr", "↑"),
    ("darr", "↓"),
    ("harr", "↔"),
    ("lArr", "⇐"),
    ("rArr", "⇒"),
    ("hearts", "♥"),
    ("check", "✓"),
    ("infin", "∞"),
    ("ne", "≠"),
    ("le", "≤"),
    ("ge", "≥"),
    ("asymp", "≈"),
    ("sum", "∑"),
    ("minus", "−"),
    ("frac12", "½"),
    ("frac14", "¼"),
    ("frac34", "¾"),
    ("sup2", "²"),
    ("sup3", "³"),
    ("iexcl", "¡"),
    ("iquest", "¿"),
];
