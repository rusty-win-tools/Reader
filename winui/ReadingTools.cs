using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private (ulong Event, ulong Original, ulong Earlier, int Filter, double Offset)? comparisonOrigin;
    private readonly Button olderReport = IconButton("\uE76B", "Older report · Alt+Left");
    private readonly Button newerReport = IconButton("\uE76C", "Newer report · Alt+Right");

    private async Task<ContentDialogResult> ShowReaderDialogAsync(ContentDialog dialog)
    {
        if (hostDialog || hostClosing)
            throw new InvalidOperationException("Finish the open dialog and try again.");
        hostDialog = true;
        try { return await dialog.ShowAsync(); }
        finally { hostDialog = false; }
    }

    private async Task OpenEarlierAsync(ulong id)
    {
        if (EventId is not ulong topic || ReportId is not ulong original) return;
        var origin = (topic, original, id, view.SelectedIndex, articleView.VerticalOffset);
        await ReadAsync(topic, id);
        comparisonOrigin = origin;
        view.SelectedIndex = 4;
    }

    private async Task ReturnAsync()
    {
        if (comparisonOrigin is not { } origin) return;
        await ReadAsync(origin.Event, origin.Original);
        view.SelectedIndex = origin.Filter;
        articleView.UpdateLayout();
        articleView.ChangeView(null, origin.Offset, null, true);
    }

    private void ShowFullReport(JsonElement article)
    {
        var actions = RustyUi.Toolbar();
        if (comparisonOrigin is { } origin)
            actions.Children.Add(Command($"Back to comparison #{origin.Original}", ReturnAsync));
        string body = article.GetProperty("body").ToString();
        actions.Children.Add(Command("Copy text", () => CopyReportAsync(body, false)));
        var originText = Hint($"From: {article.GetProperty("origin")}");
        originText.IsTextSelectionEnabled = true;
        var source = new StackPanel { Spacing = 8, Children = { actions, originText } };
        if (article.GetProperty("web").GetString() is string url)
        {
            actions.Children.Add(Command("Copy link", () => CopyReportAsync(url, true)));
            var address = Hint(url);
            address.IsTextSelectionEnabled = true;
            source.Children.Add(address);
        }
        passages.Children.Add(RustyUi.Inset(source));
        passages.Children.Add(Paragraph(body));
    }

    private async Task CopyReportAsync(string content, bool link)
    {
        if (!await ConfirmAsync(link ? "Copy the article address?" : "Copy the complete report?",
            "Clipboard history may retain a copy. Reader will not open links or share anything.", "Copy")) return;
        var package = new DataPackage();
        package.SetText(content);
        Clipboard.SetContent(package);
        Notify(link ? "Link copied." : "Report copied.", InfoBarSeverity.Success);
    }

    private async Task ClearDraftAsync()
    {
        if (Draft && await ConfirmAsync("Discard this draft?", "Only the unsubmitted report will be cleared.", "Discard"))
            paste.Text = publisher.Text = reportTitle.Text = published.Text = "";
    }

    private async Task LibraryAsync()
    {
        var profile = await CallAsync(new { op = "profile" });
        bool ready = profile.GetProperty("ready").GetBoolean();
        string detail = ready
            ? "Reload the library from disk? This clears the last undo step. A separate copy includes reports, source information, saved feed paths and corrections. It is not encrypted."
            : "Unreadable files will not be replaced. Preserve the original before moving it aside or restoring a trusted backup, then try again.";
        var prompt = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = "Library details",
            Content = new ScrollViewer { MaxHeight = 300, Content = new StackPanel { Spacing = 10, Children =
            {
                Caption("Local library file"), RustyUi.Inset(Paragraph(profile.GetProperty("file").ToString())), Paragraph(detail)
            } } },
            PrimaryButtonText = ready ? "Reload" : "Try again", SecondaryButtonText = ready ? "Save separate copy" : "",
            CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Close
        };
        var answer = await ShowReaderDialogAsync(prompt);
        if (answer == ContentDialogResult.Primary)
        {
            await RefreshAsync(reload: true);
            Notify("Library loaded. Pasted text was kept.", InfoBarSeverity.Success);
        }
        else if (answer == ContentDialogResult.Secondary)
        {
            var picker = new Microsoft.Windows.Storage.Pickers.FileSavePicker(AppWindow.Id)
            {
                SuggestedFileName = "Reader library", DefaultFileExtension = ".json"
            };
            picker.FileTypeChoices.Add("Unencrypted library copy", new List<string> { ".json" });
            if ((await picker.PickSaveFileAsync())?.Path is not string path) return;
            if (!LocalInputPaths([path])) throw new InvalidOperationException("Choose a local file.");
            await CallAsync(new { op = "backup", path, confirmed = true });
            Notify("Saved the library copy. Unsubmitted text is separate.", InfoBarSeverity.Success);
        }
    }
}
