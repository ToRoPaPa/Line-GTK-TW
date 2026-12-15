type Node = Record<string, unknown>;

function record(value: unknown): Node | undefined {
  return value && typeof value === "object" && !Array.isArray(value)
    ? value as Node
    : undefined;
}

export function flexImageUrl(value: unknown): string | null {
  if (typeof value !== "string" || value.length > 4096) return null;
  try {
    const url = new URL(value);
    const host = url.hostname;
    if (
      url.protocol !== "https:" || url.username || url.password || url.port ||
      !(host === "cdn.maac.app" || host === "scdn.line-apps.com" ||
        host.endsWith(".line-scdn.net"))
    ) return null;
    url.hash = "";
    return url.href;
  } catch {
    return null;
  }
}

function actionFor(node: Node) {
  const action = record(node.action);
  if (!action) return null;
  const kind = String(action.type ?? "postback").toLowerCase();
  const uri = action.uri ?? action.url;
  const data = kind === "message" ? action.text ?? action.data : action.data;
  return {
    kind,
    uri: typeof uri === "string" ? uri : null,
    data: typeof data === "string" ? data : null,
    label: String(action.label || node.text || action.data || uri || "Action"),
  };
}

function percent(value: unknown): number | undefined {
  if (typeof value !== "string" || !/^\d+(?:\.\d+)?%$/.test(value)) {
    return undefined;
  }
  const basisPoints = Math.round(Number(value.slice(0, -1)) * 100);
  return basisPoints <= 10000 ? basisPoints : undefined;
}

function hotspot(node: Node, rtl: boolean) {
  if (node.position !== "absolute") return null;
  const action = actionFor(node);
  const left = percent(node.offsetStart ?? "0%");
  const top = percent(node.offsetTop ?? "0%");
  const width = percent(node.width);
  const height = percent(node.height);
  if (
    !action || left == null || top == null || !width || !height ||
    left + width > 10000 || top + height > 10000
  ) return null;
  const x = rtl ? 10000 - left - width : left;
  return { rect: [x, top, width, height], action };
}

function aspectRatio(value: unknown): [number, number] | null {
  if (
    typeof value !== "string" || !/^\d+(?:\.\d+)?:\d+(?:\.\d+)?$/.test(value)
  ) {
    return null;
  }
  const [width, height] = value.split(":").map(Number);
  if (!(width > 0 && height > 0 && width <= 10000 && height <= 10000)) {
    return null;
  }
  if (Number.isInteger(width) && Number.isInteger(height)) {
    return [width, height];
  }
  const scale = 10000 / Math.max(width, height);
  return [
    Math.max(1, Math.round(width * scale)),
    Math.max(1, Math.round(height * scale)),
  ];
}

function visibleImage(node: Node) {
  return node.type === "image" && node.position !== "absolute" &&
    ![node.size, node.width, node.height].some((v) =>
      typeof v === "string" && /^0+(?:\.0+)?(?:px|%)?$/.test(v)
    );
}

type Action = NonNullable<ReturnType<typeof actionFor>>;
type Region = { rect: number[]; action: Action };
type CardImage = {
  url: string;
  ratio: [number, number] | null;
  regions: Region[];
};
export type FlexCard = {
  altText: string;
  texts: string[];
  actions: Action[];
  images: CardImage[];
  pages?: FlexCard[];
};

function children(node: Node): Node[] {
  return Array.isArray(node.contents)
    ? node.contents.map(record).filter((value) => value !== undefined)
    : [];
}

function mapImages(bubble: Node): CardImage[] {
  const images: CardImage[] = [];
  const rtl = bubble.direction === "rtl";
  const visit = (
    node: Node,
    inherited: Action | null,
    regions: Region[] = [],
    depth = 0,
  ) => {
    if (images.length >= 4 || depth > 8 || node.position === "absolute") return;
    const action = actionFor(node) ?? inherited;
    if (visibleImage(node)) {
      const url = flexImageUrl(node.url);
      if (!url) return;
      const clickable = action
        ? [{ rect: [0, 0, 10000, 10000], action }, ...regions]
        : regions;
      images.push({
        url,
        ratio: aspectRatio(node.aspectRatio),
        regions: clickable,
      });
      return;
    }
    if (node.type !== "box") return;
    const items = children(node);
    const flowing = items.filter((child) => child.position !== "absolute");
    const imageMap = node.layout === "vertical" && flowing.length === 1 &&
      visibleImage(flowing[0]);
    const areas = imageMap
      ? items.flatMap((child) => hotspot(child, rtl) ?? []).slice(0, 24)
      : [];
    for (const child of flowing) visit(child, action, areas, depth + 1);
  };
  for (const section of [bubble.hero, bubble.body]) {
    const node = record(section);
    if (node) visit(node, actionFor(bubble));
  }
  return images;
}

function bubbleCard(
  root: Node,
  altText: string,
  preferTitle: boolean,
): FlexCard {
  const texts: string[] = [];
  const actions: Action[] = [];
  const seen = new Map<string, number>();
  const walk = (value: unknown, depth = 0) => {
    if (depth > 12) return;
    if (Array.isArray(value)) {
      for (const item of value) walk(item, depth + 1);
      return;
    }
    const node = record(value);
    if (!node) return;
    const text = typeof node.text === "string" ? node.text.trim() : "";
    if (text && texts.length < 8 && !texts.includes(text)) texts.push(text);
    const action = actionFor(node);
    if (action) {
      const key = JSON.stringify([action.kind, action.uri, action.data]);
      const index = seen.get(key);
      if (index === undefined && actions.length < 24) {
        seen.set(key, actions.length);
        actions.push(action);
      } else if (
        index !== undefined &&
        actions[index].label === actions[index].uri &&
        action.label !== action.uri
      ) {
        actions[index] = action;
      }
    }
    for (const value of Object.values(node)) walk(value, depth + 1);
  };
  walk(root);
  return {
    altText: (preferTitle && texts[0]) || altText || texts[0] || "Flex message",
    texts,
    actions,
    images: mapImages(root),
  };
}

function metadataJson(value: string | undefined): Node | undefined {
  if (!value || value.length > 256 * 1024) return undefined;
  try {
    return record(JSON.parse(value));
  } catch {
    return undefined;
  }
}

export function extractFlex(meta: Record<string, string>): FlexCard | null {
  const altText = meta.ALT_TEXT || "";
  const root = metadataJson(meta.FLEX_JSON);
  if (!root && !altText) return null;
  if (root?.type === "carousel") {
    const pages = children(root).slice(0, 12)
      .map((bubble) => bubbleCard(bubble, altText, true))
      .filter((page) =>
        page.images.length || page.actions.length || page.texts.length
      );
    if (pages.length) {
      return { altText, texts: [], actions: [], images: [], pages };
    }
  }
  return bubbleCard(root ?? {}, altText, false);
}

function richLink(value: unknown): Action | null {
  const action = record(value);
  const link = record(action?.params)?.linkUri;
  if (
    action?.type !== "web" || typeof link !== "string" ||
    !/^(https?):\/\//i.test(link)
  ) {
    return null;
  }
  return { kind: "uri", uri: link, data: null, label: link };
}

function richRegion(
  listener: Node,
  width: number,
  height: number,
  actions: Node,
): Region | null {
  if (
    listener.type !== "touch" || typeof listener.action !== "string" ||
    !Array.isArray(listener.params) || listener.params.length !== 4 ||
    !listener.params.every(Number.isSafeInteger)
  ) return null;
  const [x, y, w, h] = listener.params;
  const action = richLink(actions[listener.action]);
  if (
    !action || x < 0 || y < 0 || w <= 0 || h <= 0 ||
    x + w > width || y + h > height
  ) return null;
  const left = Math.round(x / width * 10000);
  const top = Math.round(y / height * 10000);
  return {
    rect: [
      left,
      top,
      Math.round((x + w) / width * 10000) - left,
      Math.round((y + h) / height * 10000) - top,
    ],
    action,
  };
}

export function extractRich(meta: Record<string, string>): FlexCard | null {
  const markup = metadataJson(meta.MARKUP_JSON);
  if (!markup) return null;
  const altText = meta.ALT_TEXT || "";
  const actions = record(markup.actions) ?? {};
  const links = Object.values(actions).flatMap((value) => richLink(value) ?? [])
    .slice(0, 24);
  const card: FlexCard = { altText, actions: links, texts: [], images: [] };
  const canvas = record(markup.canvas);
  const scene = typeof canvas?.initialScene === "string"
    ? record(record(markup.scenes)?.[canvas.initialScene])
    : undefined;
  const width = canvas?.width;
  const height = canvas?.height;
  const source = flexImageUrl(meta.DOWNLOAD_URL || meta.PREVIEW_URL);
  if (
    !source || typeof width !== "number" || typeof height !== "number" ||
    !Number.isSafeInteger(width) || !Number.isSafeInteger(height) ||
    width <= 0 || height <= 0 || width > 10000 || height > 10000 ||
    !Array.isArray(scene?.draws) || scene.draws.length !== 1
  ) return card;
  const draw = record(scene.draws[0]);
  const image = typeof draw?.image === "string"
    ? record(record(markup.images)?.[draw.image])
    : undefined;
  // This layout uses one image filling the canvas. Leave links available
  // for richer layouts so their touch regions are never mapped to the wrong art.
  if (
    !draw || !image ||
    ![draw, image].every((part) =>
      part.x === 0 && part.y === 0 && part.w === width && part.h === height
    )
  ) return card;
  const regions: Region[] = Array.isArray(scene.listeners)
    ? scene.listeners.map(record).filter((listener) => listener !== undefined)
      .flatMap((listener) => richRegion(listener, width, height, actions) ?? [])
      .slice(0, 24)
    : [];
  card.images.push({ url: source, ratio: [width, height], regions });
  return card;
}
