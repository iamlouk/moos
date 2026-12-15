-- RUN: %dhall --normalize < %s | FileCheck %s
-- a quoted path segment works after the `text:` scheme
-- CHECK: "x"
text:./data/"file with spaces.txt"
