import { describe, expect, it } from "vitest";
import { formatMoney } from "./utils";

describe("formatMoney", () => {
  it("formats paise as INR", () => {
    expect(formatMoney(123456)).toContain("1,234.56");
  });
});
