-- RUN: %dhall --normalize < %s | FileCheck %s
-- `?` recovers a missing `text:` target
-- CHECK: "fallback"
text:./data/nope.txt ? "fallback"
