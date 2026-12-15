-- RUN: %dhall --normalize < %s | FileCheck %s
-- `./file as Text` on a quoted path segment
-- CHECK: "x"
./data/"file with spaces.txt" as Text
