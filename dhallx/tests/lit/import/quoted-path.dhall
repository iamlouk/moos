-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: "x"
./data/"file with spaces.txt" as Text
