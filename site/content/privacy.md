---
title: DiskPilot privacy
h1: Privacy
description: What DiskPilot sends from your Mac or PC, why, and how to have your email changed or deleted.
updated: 2026-12-19
---

DiskPilot scans, analyses and cleans your Mac or Windows PC on that computer itself. Nothing about your files, folders or scans leaves it. Three things do use the network, and this page lists each one. It applies to every copy of DiskPilot: the Mac app, the Windows installer and the Microsoft Store version.

## The email signup

From version 0.6.5, DiskPilot asks for your email address the first time it opens, before you can use it. It then sends this to `diskpilot.live`:

- your email address
- the DiskPilot version, for example 0.6.5
- the system version: the macOS version, for example 15.1, or the Windows build, for example 10.0.26100
- the processor type: Apple silicon or Intel on a Mac, x64 or Arm on Windows

It is sent when you sign up. From version 0.6.8, it is also sent again once after each update, so the version on record is the one you use; no confirmation email is sent for that. If the computer is offline at that moment, DiskPilot keeps it there and sends it the next time it opens. A copy stays in DiskPilot's data folder, readable only by your user account, so you are not asked again: `~/Library/Application Support/dev.diskpilot.app/signup.json` on a Mac, `%APPDATA%\dev.diskpilot.app\signup.json` on Windows.

**Why:** DiskPilot has no accounts, so before 0.6.5 there was no way to tell people that a fix was out or that their copy was outdated, or to ask what they would like changed. The email is used for that: news about new versions and fixes, and the occasional request for feedback. A few emails a year at most.

**What it is not used for:** it is not sold, shared or used for advertising, and it is not joined with anything about your files or how you use the app, because DiskPilot never sends that.

**Confirming it:** diskpilot.live then emails that address a link to confirm it. Only confirmed addresses are ever emailed again, so nobody can sign someone else up. The link works for two days, and an address gets at most one such email a day. The email is sent through [Resend](https://resend.com), which delivers it and keeps nothing else about you.

**Where it is kept:** in a database on Vercel, the host of diskpilot.live, which only the maker of DiskPilot can read. An address that is never confirmed is deleted after 30 days. A confirmed one is kept until you ask for it to be deleted.

**Changing or deleting it:** write to [devanshgoel.dev@gmail.com](mailto:devanshgoel.dev@gmail.com) from that address, and it will be changed or deleted. Every email also says how to stop receiving them.

## Update checks

Once a day DiskPilot asks GitHub whether a newer version is out, and downloads it if you choose to install it. GitHub sees that request like any other visit to a public file. DiskPilot sends nothing else with it. On Windows, the installer asks whether to turn this on; on either system you can turn it off in **Settings > Updates**. The Microsoft Store version never checks GitHub: the Microsoft Store updates it instead.

## The optional assistant

The assistant is off until you add your own API key. When you ask it a question, the question and the storage information needed to answer it (folder and file names, sizes, categories) go to the AI provider you chose, under that provider's terms. Private folders such as Mail and Messages on a Mac appear only as one total, never by name. Nothing is sent when you don't use it.

## This website

diskpilot.live counts visits with Vercel Web Analytics, which uses no cookies and does not identify you. The directory badges at the bottom of the page load from those directories.

## Connecting your AI coding agent

When you connect an AI coding agent such as Claude Code on the AI Agents page, the agent reads DiskPilot's last scan through a connection that stays on your computer. DiskPilot itself sends nothing over the network for it. What the agent then does with the answer is up to the agent and its provider's terms.
