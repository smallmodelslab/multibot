import { boardName } from "../../shared/peer";
import type { Feature } from "../features";
import { draftRouting } from "../multiwork";
import { approvals } from "./approvals";
import { checkins } from "./checkins";
import { connectors } from "./connectors";
import { draftsFeature } from "./drafts";
import { email } from "./email";
import { icons } from "./icons";
import { library } from "./library";
import { media } from "./media";
import { memory } from "./memory";
import { notifications } from "./notifications";
import { pages } from "./pages";
import { search } from "./search";
import { skills } from "./skills";
import { takeover } from "./takeover";
import { team } from "./team";
import { templates } from "./templates";
import { threads } from "./threads";
import { triggers } from "./triggers";
import { vault } from "./vault";
import { voice } from "./voice";

// The features every server has, by name in the order of the alphabet: one
// line each, for a file beside this one (README, "Adding a feature").
export const features: Feature[] = [
  approvals,
  checkins,
  connectors,
  draftsFeature,
  email,
  icons,
  library,
  media,
  memory,
  notifications,
  pages,
  search,
  skills,
  takeover,
  team,
  templates,
  threads,
  triggers,
  vault,
  voice,
];

// Cloud and computers must advertise the same rules for choosing a writer.
export const serverCapabilities = [
  ...features.map(({ name }) => name),
  boardName,
  draftRouting,
];
