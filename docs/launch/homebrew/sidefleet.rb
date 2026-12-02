# Draft cask for the Sidefleet Mac app. Not published: it goes in a tap repository the founder
# creates (see ../README.md). Version and sha256 are from the v0.2.0 release's Sidefleet.dmg.
cask "sidefleet" do
  version "0.2.0"
  sha256 "673a43026ba07dc759ad40320fd966665e3775b4ed968eb09ab960524c001301"

  url "https://github.com/foodaka/side-fleet/releases/download/v#{version}/Sidefleet.dmg"
  name "Sidefleet"
  desc "Run coding agents on your own machines, from anywhere"
  homepage "https://www.sidefleet.xyz/"

  # The same signed feed the app's built-in updater (Sparkle) reads.
  livecheck do
    url "https://github.com/foodaka/side-fleet/releases/latest/download/appcast.xml"
    strategy :sparkle
  end

  auto_updates true
  depends_on macos: ">= :sonoma"

  app "Sidefleet.app"

  zap trash: "~/Library/Preferences/xyz.sidefleet.mac.plist"
end
