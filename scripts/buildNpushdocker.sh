#!/bin/bash
# SPDX-FileCopyrightText: Copyright 2024 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0

set -e

LOG_FILE="dockerbuild_results.log"

echo "Running Docker Build..." | tee -a $LOG_FILE

#git config --global --add safe.directory /__w/PULLPIRI/PULLPIRI
git_hash=$(git rev-parse --short "$GITHUB_SHA")
git_branch=${GITHUB_REF#refs/heads/}

if [[ "$FAILED" -gt 0 ]]; then
    echo "::error ::Docker build and push failed! Check logs." | tee -a $LOG_FILE
    exit 1
fi

echo "Docker pushed successfully!" | tee -a $LOG_FILE
